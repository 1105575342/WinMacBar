# WinMacBar Windows 11 只读代码审查报告

**审查结论：当前版本不建议直接交付 Windows 11 用户使用。**

源码整体架构具备可行性，系统信息、媒体、Clash 流量和界面渲染已经进行了线程分离，但存在几个足以影响正常使用的底层问题。其中最需要优先解决的是 **Win32 消息重入导致的 Rust 崩溃、Clash Verge Rev 默认连接方式不兼容，以及 AppBar 隐藏和恢复状态冲突**。

本次审查覆盖了全部 13 个 Rust 源文件，共 4,150 行，以及 `Cargo.toml`、`Cargo.lock`、`installer.nsi`、构建配置和现有发行包。

**全程只读，没有修改、创建或删除任何项目文件。**

| 严重程度 | 数量 | 主要影响 |
|---|---:|---|
| 🔴 严重 | 5 | 进程崩溃、核心功能完全失效、配置丢失 |
| 🟠 中等 | 24 | 缩放错位、全屏冲突、节点切换失败、歌词不同步等 |
| 🟡 轻微 | 8 | 性能、资源管理、交互细节 |
| 合计 | **37** | |

以下结论区分了源码可以直接确定的缺陷、特定条件下必然发生的故障，以及需要 Windows 11 实机验证的兼容性风险。

---

# 一、🔴 严重问题

## S01. Win32 窗口消息重入导致 `RefCell` 重复借用，直接崩溃

**这是整个项目中最严重的问题，优先级最高。**

| 文件 | 行号 |
|---|---|
| `src/main.rs` | 99–101、422–426、674–678 |
| `src/main.rs` | 275–285、578–586、610、627、652–662 |
| `src/tray.rs` | 138–147 |
| `src/appbar.rs` | 73–81 |
| `Cargo.toml` | 57 |

### 原因

当前主窗口和弹窗共用同一个线程局部变量。

```rust
thread_local! {
    static RUNTIME: RefCell<Option<UiRuntime>> =
        const { RefCell::new(None) };
}
```

两个窗口过程进入时都执行：

```rust
let mut opt = cell.borrow_mut();
let Some(rt) = opt.as_mut() else {
    return None;
};
```

问题在于，整个消息处理期间一直持有 `RefMut`，期间又调用了 Windows 可以同步发送窗口消息的 API。

例如点击 Clash 按钮。

```text
WM_LBUTTONUP
    ↓
bar_wnd_proc
    ↓
RUNTIME.borrow_mut()
    ↓
toggle_clash_popup()
    ↓
SetWindowPos(popup_hwnd)
    ↓
Windows 同步发送 WM_WINDOWPOSCHANGING
    ↓
popup_wnd_proc
    ↓
RUNTIME.borrow_mut()
    ↓
panic: RefCell already borrowed
    ↓
进程终止
```

即便第二次进入的消息根本不在 `match` 的处理范围内，也已经执行了第二次 `borrow_mut()`。

微软文档明确说明了 `SetWindowPos` 的位置变更消息行为，以及 `TrackPopupMenu` 会向所属窗口发送菜单消息。[SetWindowPos](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowpos) · [TrackPopupMenu](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-trackpopupmenu)

Rust 的 `RefCell::borrow_mut()` 在已有借用时会触发 panic。[Rust RefCell 文档](https://doc.rust-lang.org/std/cell/struct.RefCell.html)

而项目 Release 配置为：

```toml
panic = "abort"
```

意味着触发后直接结束进程，同时跳过依赖 `Drop` 的正常清理流程。

### 可能触发崩溃的操作

| 操作 | 触发位置 | 风险 |
|---|---|---|
| 点击左上角菜单 | `main.rs:578` | 极高 |
| 右键顶部状态栏 | `main.rs:610` | 极高 |
| 点击托盘图标 | `main.rs:627` | 极高 |
| 打开 Clash 弹窗 | `main.rs:276` | 极高 |
| 关闭 Clash 弹窗 | `main.rs:304` | 极高 |
| 进入全屏游戏 | `main.rs:652` | 极高 |
| 退出全屏游戏 | `main.rs:654` | 极高 |
| 更改屏幕分辨率、DPI | `main.rs:464` | 极高 |
| 绘制时触发背景擦除消息 | `main.rs:447、683` | 条件性风险 |

`BeginPaint` 在更新区域被标记为需要擦除背景时也会同步发送 `WM_ERASEBKGND`，因此首次绘制阶段同样需要排查。[BeginPaint 官方说明](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-beginpaint)

### 具体修复方案

推荐彻底调整窗口消息处理结构。

1. 在短作用域内借用 `RUNTIME`，读取必要状态并生成操作结果。
2. 释放 `RefMut`。
3. 再调用 `ShowWindow`、`SetWindowPos`、`TrackPopupMenu` 等可能重入的 API。
4. 操作结束后重新借用状态，提交结果。
5. 将需要延迟执行的操作通过自定义 `WM_APP` 消息投递。

例如菜单应拆成三个阶段：

```rust
let args = RUNTIME.with(|cell| {
    let runtime = cell.borrow();
    let rt = runtime.as_ref()?;
    Some(collect_menu_args(rt))
});

// 此处不持有 RUNTIME 的借用
let cmd = show_context_menu(...);

// 重新进入短作用域处理结果
dispatch_menu_command(cmd);
```

可以使用 `try_borrow_mut()` 作为临时防崩溃措施，但不能把所有重入消息直接丢给 `DefWindowProcW`，否则可能遗漏必要的尺寸、激活和绘制状态更新。

**建议先解决这项，再进行任何其他 Windows 实机功能测试。**

---

## S02. Clash Verge Rev 默认使用命名管道时，整个联动功能失效

| 文件 | 行号 |
|---|---|
| `src/clash.rs` | 44–93、95–110、179–191 |
| `src/config.rs` | 25–31、53–55 |
| `src/render.rs` | 570、648–676 |

### 原因

当前连接发现逻辑仅支持 HTTP/HTTPS。

虽然已经搜索了 Clash Verge Rev 的常规目录，但读取的字段只有：

```rust
yaml.get("external-controller")
    .or_else(|| yaml.get("clash_core_external_controller"))
```

没有读取：

```yaml
external-controller-pipe
```

我核对了 Clash Verge Rev **v2.5.1 官方源码**。

该版本的 `verge.yaml` 配置模型中：

```yaml
enable_external_controller: false
```

为默认设置。生成运行配置时，如果 HTTP 外部控制器没有启用，`external-controller` 会被设置为空字符串。

Windows 下实际可能出现以下结构：

```yaml
external-controller: ''
external-controller-pipe: '\\.\pipe\verge-mihomo'
```

参考 [Verge 配置定义](https://github.com/clash-verge-rev/clash-verge-rev/blob/v2.5.1/src-tauri/src/config/verge.rs#L426)、[运行配置生成逻辑](https://github.com/clash-verge-rev/clash-verge-rev/blob/v2.5.1/src-tauri/src/enhance/mod.rs#L395-L407)、[控制器配置源码](https://github.com/clash-verge-rev/clash-verge-rev/blob/v2.5.1/src-tauri/src/config/clash.rs#L68-L81)。

### 实际后果

对于仅开放 Named Pipe、没有其他可用 HTTP 控制器的实例：

- Clash Verge 已经正常运行。
- 系统代理和 TUN 可以正常使用。
- WinMacBar 永远检测不到 Clash。
- 顶部 Clash 按钮完全不出现。
- 无法查看当前节点、切换模式和测速。
- 9097、9090 端口回退逻辑也无法解决。

这是明确的功能兼容性缺陷。

### 具体修复方案

建立统一的控制器连接类型。

```rust
enum ClashEndpoint {
    Http {
        url: String,
        secret: String,
    },
    NamedPipe {
        path: String,
    },
}
```

推荐连接发现顺序：

1. 用户明确指定的控制器。
2. `clash-verge.yaml` 中实际生效的 Named Pipe。
3. 已启用的 HTTP 控制器。
4. 经过身份验证的本地默认控制器。

Named Pipe 支持需要增加 Windows 管道传输能力，在管道上实现 Mihomo HTTP API 请求和流式响应读取。

同时处理权限不足、管道被占用、核心重启和连接取消。

不要直接写死 `\\.\pipe\verge-mihomo`。上游开发分支已经存在带实例标识的管道命名逻辑。[上游目录与 IPC 定义](https://github.com/clash-verge-rev/clash-verge-rev/blob/dev/src-tauri/src/utils/dirs.rs)

---

## S03. 超窄屏或高 DPI 下打开 Clash 弹窗会触发 `clamp()` panic

**文件：** `src/main.rs:263–273`

```rust
let x = anchor_x.clamp(
    rt.bar_x + 8,
    rt.bar_x + rt.bar_w - phys_w - 8
);
```

Rust 的整数 `clamp(min, max)` 要求 `min <= max`。

当前代码没有保证这个条件。

弹窗逻辑宽度为 304 DIP，因此：

| 系统缩放 | 弹窗物理宽度 | 保证不崩溃的最小屏幕宽度 |
|---|---:|---:|
| 100% | 304 px | 320 px |
| 125% | 380 px | 396 px |
| 150% | 456 px | 472 px |
| 200% | 608 px | 624 px |
| 250% | 760 px | 776 px |

例如竖屏、远程桌面、小尺寸虚拟显示器或特殊缩放环境中，状态栏宽度小于对应阈值时，执行这行代码必然 panic。

### 修复方案

先限制弹窗实际宽度，再计算坐标边界。

```rust
let margin = (8.0 * scale).round() as i32;
let max_w = (rt.bar_w - margin * 2).max(1);
let phys_w = desired_w.min(max_w);

let min_x = rt.bar_x + margin;
let max_x = (rt.bar_x + rt.bar_w - phys_w - margin)
    .max(min_x);

let x = anchor_x.clamp(min_x, max_x);
```

同时根据最终实际宽度重新布局弹窗内容。

---

## S04. 配置文件解析失败时，程序会直接覆盖用户原有配置

| 文件 | 行号 |
|---|---|
| `src/config.rs` | 88–105 |
| `src/main.rs` | 355–357、371–374 |

```rust
if let Ok(raw) = fs::read_to_string(&path) {
    if let Ok(cfg) = serde_json::from_str::<AppConfig>(&raw) {
        return cfg;
    }
}

let cfg = Self::default();
let _ = cfg.save();
```

下面几种情况都会走到默认配置保存逻辑：

- JSON 少写一个逗号。
- 用户填写了错误的枚举值。
- 配置文件正在被编辑器保存。
- 用户把透明度写成了超出 `u8` 范围的数值。
- 文件暂时读取失败但随后可以写入。

更严重的是，点击「打开配置文件」之前还会主动执行：

```rust
let _ = rt.state.read().config.save();
```

用户刚刚在外部编辑器中保存了新配置，尚未点击重新加载，再次点击打开配置文件，就可能把新内容覆盖为旧的内存配置。

### 修复方案

- 只有确认文件不存在时才能创建默认配置。
- 解析失败时保留原文件，显示错误信息。
- 重新加载失败时继续使用上一次有效配置。
- 删除 `CMD_OPEN_CONFIG` 中无条件执行的 `save()`。
- 保存采用临时文件加原子替换，避免中途退出造成文件截断。
- 验证 `bar_height`、`lyric_offset_ms` 等数值范围。

---

## S05. 安装和卸载使用强制结束进程，绕过 AppBar 清理

| 文件 | 行号 |
|---|---|
| `installer.nsi` | 28–32、57–71 |
| `src/main.rs` | 241–244、383–385 |
| `src/appbar.rs` | 87–114 |
| `src/tray.rs` | 67–86 |

安装和卸载都直接执行：

```nsis
nsExec::ExecToStack 'taskkill /F /IM WinMacBar.exe'
```

### 问题

`/F` 会强制终止进程，正常退出流程无法执行。

被跳过的操作包括：

- `ABM_REMOVE`
- `Shell_NotifyIconW(NIM_DELETE)`
- AppBar 和托盘对象的 `Drop`
- 正在进行的配置、歌词缓存写入

同时，`/IM WinMacBar.exe` 会匹配当前权限范围内所有同名进程，包括其他目录中的便携版实例。

强制终止后，Explorer 可能自行清理失效窗口对应的占位，但程序没有保证及时恢复工作区，存在桌面顶部残留空白、托盘残影等风险。

### 修复方案

推荐安装器与主程序建立正常退出协议：

```text
查找 WinMacBarTopClass
    ↓
发送 WM_CLOSE 或专用退出消息
    ↓
主程序主动注销 AppBar
    ↓
删除托盘图标
    ↓
销毁弹窗及主窗口
    ↓
等待目标进程退出
    ↓
执行安装或卸载
```

超时后再提供明确的强制退出选项，并按目标实例 PID 处理。

另外，`ExecToStack` 的返回码和命令输出当前都没有 `Pop`，安装脚本也没有判断执行成功与否。[NSIS nsExec 文档](https://nsis.sourceforge.io/NsExec_plug-in)

---

# 二、🟠 中等问题

## A. Win32、DWM Acrylic 与 Direct2D

### M01. Acrylic 设置失败完全没有降级处理

**文件：** `src/dwm.rs:13–50`、`src/render.rs:281–283、844–846`

所有 DWM 调用均忽略结果：

```rust
let _ = DwmExtendFrameIntoClientArea(...);
let _ = DwmSetWindowAttribute(...);
```

`DWMWA_SYSTEMBACKDROP_TYPE` 正式支持的最低 Windows 11 版本为 Build 22621。[微软 DWM 文档](https://learn.microsoft.com/windows/win32/api/dwmapi/ne-dwmapi-dwm_systembackdrop_type)

Windows 11 早期版本、关闭透明效果、部分远程桌面环境及系统视觉效果限制下，最终可能只显示深色背景。

**修复建议**

- 检查每次 DWM 调用返回的 HRESULT。
- 保存实际启用的背景模式。
- Acrylic 不可用时使用明确的不透明深色背景。
- 处理系统主题、颜色和合成状态变化后重新应用效果。

---

### M02. 当前透明合成方案不能保证最终得到预期的毛玻璃效果

**文件：** `src/main.rs:159–193`、`src/render.rs:190–215、275–283`

当前使用：

```rust
WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE
WS_POPUP
```

配合：

```rust
DXGI_FORMAT_B8G8R8A8_UNORM
D2D1_ALPHA_MODE_PREMULTIPLIED
```

**这里需要澄清一个容易误判的问题。**

微软官方明确支持 `ID2D1HwndRenderTarget` 使用 BGRA8 和 `PREMULTIPLIED` 的组合，因此不能判定该组合必然创建失败。[Direct2D 支持的像素格式](https://learn.microsoft.com/en-us/windows/win32/direct2d/supported-pixel-formats-and-alpha-modes)

但 Direct2D 渲染目标支持 Alpha，并不能单独保证普通 HWND 的最终桌面合成一定按预期显示。

| 检查项 | 审查结果 |
|---|---|
| `WS_POPUP` | 可以用于无边框状态栏 |
| `D2D1_ALPHA_MODE_PREMULTIPLIED` | 格式合法 |
| 未设置 `WS_EX_LAYERED` | 不能据此直接判错 |
| `DwmExtendFrameIntoClientArea(-1)` | 使用方式合理 |
| 最终能否正确透出 Acrylic | 需要实机验证 |
| 是否一定出现黑屏 | 没有足够证据 |
| 是否可能呈现不透明深色 | 存在风险 |

**修复建议**

短期保留当前 HWND 渲染架构，增加背景能力检测和稳定降级。

如果产品要求可靠的逐像素透明合成，推荐评估：

```text
Direct3D 11
    ↓
DXGI Composition Swap Chain
    ↓
Direct2D DeviceContext
    ↓
DirectComposition
    ↓
HWND
```

不要直接给现有窗口补上 `WS_EX_LAYERED` 就认为问题已经解决，这会引入另一套合成路径。

---

### M03. Direct2D 设备丢失和 Resize 失败处理不完整

**文件：** `src/render.rs:253–272、285–316、774–776、816–850、1220–1222`

正常绘制结束时已经处理了：

```rust
if rt.EndDraw(None, None).is_err() {
    self.rt = None;
}
```

这一点是正确的。

但是：

- `Resize()` 失败被忽略。
- `CreateHwndRenderTarget()` 失败被 `.ok()` 吞掉。
- 创建画刷失败后的提前返回路径没有检查 `EndDraw()` 结果。
- 主栏命中区域在确认本帧成功显示前就已经被更新。

切换显示设备、显卡驱动重置、休眠恢复后可能出现空白、渲染冻结或鼠标热点与上一帧不匹配。

**修复建议**

统一处理渲染错误，任何设备相关资源失效时释放对应目标和画刷，在下一帧重建。成功提交画面后再提交 HitZones。

---

### M04. 窗口创建和消息循环缺乏必要的错误处理

**文件：** `src/main.rs:125、136–198、231–239`

存在以下问题：

- `RegisterClassW()` 返回值未检查。
- `GetModuleHandleW()` 失败后使用默认空句柄。
- 窗口创建和 D2D 初始化直接 `expect()`。
- `SetTimer()` 未判断是否成功。
- `GetMessageW()` 使用 `.as_bool()` 处理。

最后一个问题比较隐蔽。

`GetMessageW()` 有三种返回结果：

| 返回值 | 含义 |
|---|---|
| 大于 0 | 获得正常消息 |
| 0 | 收到退出消息 |
| -1 | 调用失败 |

当前代码会把 -1 也当成 true。[GetMessage 官方文档](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getmessage)

**修复建议**

显式判断三个分支。初始化失败时返回可诊断的错误，并在已经注册 AppBar 的情况下主动注销。

---

### M05. Clash 弹窗按 Alt+F4 后可能永久失效

**文件：** `src/main.rs:668–786`

弹窗窗口过程没有处理 `WM_CLOSE`。

因为弹窗创建时没有设置 `WS_EX_NOACTIVATE`，打开后还会调用 `SetForegroundWindow()`，所以它可以成为激活窗口。

按 Alt+F4 时，默认窗口过程会调用 `DestroyWindow()`。[WM_CLOSE 官方说明](https://learn.microsoft.com/en-us/windows/win32/winmsg/wm-close)

之后 `UiRuntime` 中仍保存着旧的 `popup_hwnd`，后续代码继续对失效句柄执行显示和绘制操作。

**修复建议**

弹窗单独处理：

```rust
WM_CLOSE => {
    // 隐藏弹窗并同步状态
    // 保留 HWND 供下次打开
    return LRESULT(0);
}
```

必要时增加 Escape 关闭操作，并在 `WM_NCDESTROY` 中清理失效句柄。

---

## B. DPI 缩放与鼠标命中

### M06. Direct2D 的 DPI 与窗口 DPI 没有显式同步

**文件：** `src/render.rs:197–215、253–276、816–842`、`src/main.rs:461–470、524–527、558–561、709–711`

当前创建渲染目标时：

```rust
let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
    pixelFormat: ...,
    ..Default::default()
};
```

`dpiX` 和 `dpiY` 都是 0。

对于 `ID2D1HwndRenderTarget`，这种情况默认使用 Direct2D Factory 最近读取的系统 DPI。[ID2D1RenderTarget::SetDpi](https://learn.microsoft.com/en-us/windows/win32/api/d2d1/nf-d2d1-id2d1rendertarget-setdpi)

而鼠标位置使用：

```rust
let lx = px as f32 * 96.0 / dpi;
```

这里的 DPI 来自当前窗口。

当系统 DPI 与当前显示器 DPI 不同时，两套坐标将产生偏差。

### 实际计算示例

假设 Direct2D 目标仍使用 96 DPI，用户把窗口所在显示器设置为 150%。

| 项目 | 数值 |
|---|---:|
| 实际鼠标位置 | 900 px |
| Direct2D 绘制坐标 | 900 DIP |
| 鼠标换算后坐标 | 600 DIP |
| 两者偏差 | 300 DIP |

同一台电脑启动时，如果系统 DPI 和主屏 DPI 一致，125%、150%、200% 均有可能正常显示。当前代码缺陷主要集中在动态调整缩放和混合 DPI 显示器环境。

**修复建议**

创建和每次 DPI 变化时执行：

```rust
let dpi = GetDpiForWindow(hwnd).max(96) as f32;
rt.SetDpi(dpi, dpi);
```

统一使用下列坐标规则：

| 对象 | 单位 |
|---|---|
| AppBar 注册矩形 | 物理像素 |
| `SetWindowPos` | 物理像素 |
| RenderTarget Resize | 物理像素 |
| `rt.GetSize()` | DIP |
| Direct2D 绘制 | DIP |
| HitZones | DIP |
| 鼠标输入 | 物理像素转 DIP |
| 弹窗位置 | DIP 转物理像素一次 |

---

### M07. `WM_DPICHANGED` 处理不完整，弹窗完全没有处理

**文件：** `src/main.rs:461–473、668–786`

主栏将 `WM_DISPLAYCHANGE` 和 `WM_DPICHANGED` 合并处理，没有使用消息携带的新 DPI 和建议矩形。

弹窗没有处理：

- `WM_DPICHANGED`
- `WM_DISPLAYCHANGE`
- `WM_SIZE`

当用户调整系统缩放、切换主显示器，或连接、断开外接屏时，存在主栏和弹窗分别保持不同渲染尺寸的风险。

**修复建议**

主栏根据新 DPI 重新协商 AppBar 区域，弹窗根据新 DPI、当前节点数、主栏位置独立重新计算。两者均同步设置 Direct2D DPI。[WM_DPICHANGED 官方说明](https://learn.microsoft.com/en-us/windows/win32/hidpi/wm-dpichanged)

---

### M08. Clash 弹窗高度没有限制在屏幕可用范围内

**文件：** `src/main.rs:263–275`、`src/render.rs:1010–1218`

当前最大弹窗高度：

```rust
228 + 8 * 27 = 444 DIP
```

我按实际绘制代码逐行计算了最终布局。

| 节点数量 | 弹窗设计高度 | 最后一个按钮底部 | 剩余空间 |
|---|---:|---:|---:|
| 0 | 255 DIP | 252 DIP | 3 DIP |
| 1 | 255 DIP | 253 DIP | 2 DIP |
| 8 | 444 DIP | 442 DIP | 2 DIP |

说明原有布局计算本身基本成立。

真正的问题是没有考虑屏幕高度。

| 缩放 | 状态栏高度 | 最大弹窗高度 | 弹窗底部位置 |
|---|---:|---:|---:|
| 100% | 32 px | 444 px | 480 px |
| 125% | 40 px | 555 px | 600 px |
| 150% | 48 px | 666 px | 720 px |
| 200% | 64 px | 888 px | 960 px |

例如 1366×768 屏幕使用 200% 缩放，弹窗底部会超出物理屏幕 192 px，尚未考虑底部任务栏。

另外，弹窗打开后刷新节点数量，窗口高度也不会跟随重新计算。

**修复建议**

根据 `MONITORINFO.rcWork` 计算可用高度，动态决定可见节点行数，并让滚轮逻辑使用实际可见行数。

---

### M09. 高缩放或窄屏下左右区域会相互覆盖

**文件：** `src/render.rs:330–464、467–647、678–690`

当前左侧和右侧分别独立布局，只有歌词区域考虑了剩余空间。

极端情况下：

- 左侧 Logo、应用名、CPU、RAM 合计约 346 DIP。
- 右侧时钟、电池、Wi-Fi、Clash 至少约 322 DIP。

两侧合计约 668 DIP，尚未保留安全间距。

1280 像素宽度、200% 缩放下，逻辑宽度只有 640 DIP，左右区域存在直接重叠的条件。

**修复建议**

增加布局优先级：

```text
空间不足
    ↓
缩短活动应用名称
    ↓
隐藏歌词区域
    ↓
压缩 CPU / RAM
    ↓
移除低优先级状态
    ↓
保留时间和必要操作入口
```

---

### M10. 左上角菜单的弹出方向设置错误

**文件：** `src/main.rs:578–585`、`src/tray.rs:129–147`

左上角菜单锚点在状态栏下方：

```rust
Some((rt.bar_x + 8, rt.bar_y + rt.bar_h + 2))
```

实际却使用：

```rust
TPM_BOTTOMALIGN
```

该参数表示菜单底部与指定坐标对齐，会优先尝试向上展开。靠近屏幕顶部时，Windows 可能再次调整位置。

托盘和顶部菜单共用同样的定位方向，不符合两者的实际位置。

**修复建议**

顶部使用 `TPM_TOPALIGN`，托盘根据鼠标所在位置决定对齐方式，同时对 8 px、2 px 等边距进行 DPI 换算。

---

## C. AppBar 与全屏游戏

### M11. 全屏隐藏时仍保留工作区占位和 TOPMOST 状态

**文件：** `src/main.rs:643–666`、`src/appbar.rs:39–83`

当前进入全屏只执行：

```rust
ShowWindow(rt.bar_hwnd, SW_HIDE);
```

没有改变 AppBar 占位，也没有调整 Z-order。

隐藏窗口本身不会继续绘制覆盖游戏，但注册的工作区占位仍然存在，部分按照工作区创建的无边框窗口可能无法真正覆盖完整屏幕。

微软对于 `ABN_FULLSCREENAPP` 的要求是，全屏应用打开时 AppBar 应下降到 Z-order 底部，最后一个全屏应用关闭后恢复原有层级。[Using Application Desktop Toolbars](https://learn.microsoft.com/en-us/windows/win32/shell/application-desktop-toolbars)

**修复建议**

推荐将显示状态与工作区占位分别管理。

| 状态 | 窗口 | Z-order | AppBar |
|---|---|---|---|
| 正常 | 显示 | TOPMOST | 已注册 |
| 手动隐藏 | 隐藏 | 非置顶 | 注销 |
| 全屏游戏 | 隐藏 | BOTTOM | 按占位策略处理 |
| 退出全屏 | 显示 | 恢复 TOPMOST | 重新协商位置 |
| 退出程序 | 销毁 | — | 注销 |

全屏期间如果注销 AppBar，需要保留定时检测机制，否则无法继续依赖已经注销的 AppBar 接收退出全屏通知。

---

### M12. 全屏通知和定时检测会互相覆盖

**文件：** `src/main.rs:474–478、504–509、643–653`、`src/fullscreen.rs:16–74`

当前有两个独立的状态来源：

1. Windows Shell 的 `ABN_FULLSCREENAPP`。
2. 每 500ms 一次的前台窗口检测。

两者直接修改同一个 `fullscreen_hidden`。

可能发生：

```text
Shell 通知进入全屏
    ↓
状态栏隐藏
    ↓
前台窗口短暂切换
    ↓
定时器判定非全屏
    ↓
状态栏恢复
    ↓
游戏再次获得前台
    ↓
状态栏再次隐藏
```

可能出现闪烁、游戏画面顶部短暂出现状态栏等问题。

**修复建议**

分别保存 Shell、前台窗口和独占全屏检测结果，通过统一状态计算决定显示行为。退出全屏增加约 300–800ms 的稳定判定，避免短暂焦点变化导致反复切换。

---

### M13. 关闭自动隐藏配置后，AppBar 通知仍然会隐藏状态栏

**文件：** `src/main.rs:474–478、504–509`、`src/config.rs:42–43`

定时器检查了：

```rust
config.auto_hide_fullscreen
```

但是 `WM_APPBAR_CALLBACK` 分支没有检查。

因此将：

```json
"auto_hide_fullscreen": false
```

写入配置后，Shell 仍然可以触发隐藏。

更糟的是，如果关闭配置时状态栏正在隐藏，后续定时器不会主动恢复它。

**修复建议**

所有入口都经过同一个最终可见性判断：

```rust
let visible = !user_hidden
    && !(auto_hide_fullscreen && fullscreen_detected);
```

配置重载后立即重新计算。

---

### M14. Explorer 重启后 AppBar 无法正确重新注册

**文件：** `src/main.rs:428–441`、`src/appbar.rs:39–42`

Explorer 重启后，系统内部原有 AppBar 注册信息消失。

程序虽然处理了 `TaskbarCreated`，但内部：

```rust
registered: true
```

仍然保持不变。

重新调用：

```rust
register_and_position()
```

时会跳过：

```rust
SHAppBarMessage(ABM_NEW, ...)
```

因此可能出现托盘恢复正常，但顶部栏失去占位，浏览器最大化后被遮挡。

**修复建议**

收到 `TaskbarCreated` 后明确重置注册状态，再执行 `ABM_NEW`，并检查注册结果。

---

### M15. AppBar 协议实现不完整

**文件：** `src/appbar.rs:39–42、64–81、101–107`、`src/main.rs:444–479`

目前只处理了：

```rust
ABN_FULLSCREENAPP
```

缺少必要的 Shell 协调操作。

| 消息 | 当前处理 | 应有操作 |
|---|---|---|
| `ABN_POSCHANGED` | 无 | 重新协商位置 |
| `WM_WINDOWPOSCHANGED` | 无 | 发送 `ABM_WINDOWPOSCHANGED` |
| `WM_ACTIVATE` | 主栏未处理 | 发送 `ABM_ACTIVATE` |
| `ABM_NEW` 返回值 | 忽略 | 成功后才能标记已注册 |

此外，`ABM_SETPOS` 返回后又对实际窗口尺寸执行 `.max(320)` 和 `.max(24)`，可能导致窗口与 Shell 预留矩形不一致。

**修复建议**

实现完整的 AppBar 生命周期，增加防重入和位置变化判断。窗口使用 Shell 最终确认的矩形，最小尺寸限制应放在协商前处理。

---

### M16. 手动隐藏、配置重载和显示器变化会互相破坏状态

**文件：** `src/main.rs:318–340、371–382、428–439、461–471`、`src/appbar.rs:73–81`

`register_and_position()` 始终带有：

```rust
SWP_NOACTIVATE | SWP_SHOWWINDOW
```

导致下面的流程成立：

```text
用户手动隐藏状态栏
    ↓
托盘选择重新加载配置
    ↓
register_and_position()
    ↓
SWP_SHOWWINDOW
    ↓
状态栏重新出现
    ↓
user_hidden 仍然为 true
```

之后渲染定时器又可能由于 `user_hidden` 为 true 而停止刷新，形成显示着但不更新的状态栏。

全屏期间发生 DPI、分辨率变化也有类似问题。

**修复建议**

将注册、定位和显示拆成三个独立操作，所有显示行为由统一状态管理函数决定。

---

### M17. 全屏判定存在多显示器误判和普通窗口误判

**文件：** `src/fullscreen.rs:18–23、47–74`

代码在检查目标显示器之前直接执行：

```rust
if state == QUNS_RUNNING_D3D_FULL_SCREEN
    || state == QUNS_BUSY
{
    return true;
}
```

`QUNS_BUSY` 还可能表示系统处于演示设置状态。[Windows 通知状态定义](https://learn.microsoft.com/en-us/windows/win32/api/shellapi/ne-shellapi-query_user_notification_state)

这意味着在副屏播放全屏视频、系统处于演示模式时，主屏状态栏也可能隐藏。

同时，`GetWindowRect()` 可能包含不可见的窗口调整边框，存在判断误差。[GetWindowRect](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getwindowrect)

**修复建议**

优先验证目标 HWND 与状态栏是否属于同一显示器。无边框全屏使用实际可见边界判断，结合 `DWMWA_EXTENDED_FRAME_BOUNDS` 和窗口样式区分普通最大化窗口。

---

## D. Clash Verge 联动

### M18. YAML 读取目录基本正确，但配置结构和便携版支持不完整

**文件：** `src/clash.rs:51–91`

核对上游后，当前目录：

```text
%APPDATA%\io.github.clash-verge-rev.clash-verge-rev
```

对于常规安装版是合理的。

但三个文件的角色需要区分。

| 文件 | 主要用途 | 当前问题 |
|---|---|---|
| `verge.yaml` | Verge 客户端配置 | 未解析控制器启用状态 |
| `config.yaml` | 核心基础配置 | 可能包含尚未生效的控制器地址 |
| `clash-verge.yaml` | 生成后的运行配置 | 未读取管道字段 |

上游便携版还存在：

```text
<Clash Verge 安装目录>\.config\<APP_ID>\
```

当前完全没有覆盖。[Clash Verge Rev 目录源码](https://github.com/clash-verge-rev/clash-verge-rev/blob/v2.5.1/src-tauri/src/utils/dirs.rs#L19-L61)

此外，当前解析 `secret` 只接受 YAML 字符串。上游还兼容数字和布尔类型的标量配置。[上游 Clash 配置解析](https://github.com/clash-verge-rev/clash-verge-rev/blob/v2.5.1/src-tauri/src/config/clash.rs#L160-L165)

**修复建议**

按运行配置、控制器开关、基础配置的优先级组合解析，支持用户指定配置目录及便携版路径。避免将未生效的端口误判成当前控制器。

---

### M19. 控制器探测可能连接错误的服务，并将密钥发送到错误端口

**文件：** `src/clash.rs:47–49、85–89、119–124、179–189`

默认端口探测时复用了用户手动配置的密钥。

```rust
candidates.push((
    default_url.to_string(),
    cfg_secret.trim().to_string()
));
```

与此同时，存活检测只有：

```rust
req.call().is_ok()
```

没有判断 `/version` 返回的数据是否符合 Mihomo 接口结构。

如果用户配置的控制器不可用，而其他默认端口上存在不同服务，就可能向非目标服务发送认证信息，并误判在线。

**修复建议**

- 密钥严格与其来源控制器绑定。
- 手动指定地址时默认不携带其密钥探测其他地址。
- 检查 `/version` 返回 JSON 中的版本数据及 `/proxies` 结构。
- 自动发现限制在可信的本机控制器范围内。
- 禁止在错误日志中输出认证头和密钥。

---

### M20. 重载配置后，旧 Clash 控制器可能一直被使用

**文件：** `src/clash.rs:127–166、419–456`、`src/main.rs:371–382`

只要旧控制器 `/version` 仍然正常，代码就持续使用 `active_endpoint`。

这意味着用户修改了：

```json
"clash_url": "...",
"clash_secret": "..."
```

并点击重新加载配置，仍然可能继续操作旧实例。

`traffic_loop()` 也没有在连接有效期间重新判断控制器是否已经变化。

**修复建议**

为控制器配置维护版本号。地址、认证信息或控制器类型发生变化时，废弃旧连接，取消旧流量读取，并重新发现控制器。

---

### M21. `/traffic` 流式读取断线后可能保留错误网速

**文件：** `src/clash.rs:419–460`、`src/state.rs:212–218`

目前采用：

```rust
let reader = BufReader::new(resp.into_reader());

for line in reader.lines() {
    ...
}
```

这一读取方式本身是正确的。Mihomo 官方实现支持普通 HTTP 的逐行 JSON 输出，并约每秒刷新一次。[Mihomo traffic 实现](https://github.com/MetaCubeX/mihomo/blob/Meta/hub/route/server.go#L349-L385)

现有代码也已经设置了 5 秒读取超时和 2 秒重连等待。

实际问题在于：

- 流连接失败没有清空代理网速。
- `/version` 正常、`/traffic` 异常时仍维持已连接状态。
- 正常持续输出的旧流无法响应控制器切换。
- 不存在最后一次成功收到数据的时间记录。
- 收到不完整数据时没有单行长度上限。

例如最后收到下载速度 15 MB/s，流量连接断开后，状态栏可能一直显示 15 MB/s。

**修复建议**

增加独立的：

```rust
traffic_connected
last_traffic_update
endpoint_generation
```

超过约 3–5 秒没有有效流量数据时清零或显示不可用。每次写入前验证连接版本，旧连接不得覆盖新实例数据。

---

### M22. 规则模式可能错误选择 GLOBAL 代理组

**文件：** `src/clash.rs:273–319`

当前优先级数组包含：

```rust
"Select",
"GLOBAL",
```

后面才执行：

```rust
// Fallback: pick Selector with the largest node list
```

如果用户的真实节点选择组名称是：

```text
🚀 手动选择
🌍 国外流量
🔰 代理选择
```

而不是预设名称，同时 `GLOBAL` 存在，就可能提前选中 `GLOBAL`。

此时用户在规则模式切换节点，界面显示已经切换，但实际规则仍经过其他代理组。

另外，用户指定的 `preferred` 只检查是否存在，没有验证是否允许手动选择。

**修复建议**

1. 全局模式优先 `GLOBAL`。
2. 规则模式优先用户指定的有效可切换组。
3. 尝试匹配常见代理组。
4. 选择其他有效的非 GLOBAL 代理组。
5. 最后才考虑 GLOBAL，并明确提示当前操作对象。

建议直接允许用户在弹窗内切换目标代理组。

---

### M23. 节点和模式切换失败时，界面仍会显示成功

**文件：** `src/main.rs:752–760`、`src/clash.rs:345–355`

点击后先修改本地状态：

```rust
rt.state.write().clash.current_node = node.clone();
```

随后发送 API 请求：

```rust
let _ = req.send_json(...);
```

HTTP 401、400、404、超时等错误全部被忽略。

同时 `/configs` 请求失败会直接把模式回退成 `"rule"`，`/proxies` 失败则保留之前的数据。

还有一个竞态问题，弹窗保存的是节点名称，点击时才重新获取当前代理组。如果后台刚刚刷新了代理组，就可能向错误的组提交节点。

**修复建议**

- 每个节点 Hit 同时保存代理组、原始节点名和数据版本。
- 切换操作增加 pending 状态。
- 检查 HTTP 返回结果。
- 重新读取实际模式及代理组 `now` 字段。
- 回读一致后显示成功，失败则恢复原值并提示。

Mihomo 的代理更新接口会明确校验代理组是否支持切换，并返回失败信息。[Mihomo 代理接口源码](https://github.com/MetaCubeX/mihomo/blob/Meta/hub/route/proxies.go#L68-L94)

---

### M24. 批量测速会阻塞所有 Clash 控制命令

**文件：** `src/clash.rs:112–116、127–166、380–415`

```rust
for n in nodes {
    let d = test_single_delay(agent, url, secret, &n);
    results.insert(n, d);
}
```

最多测试 20 个节点，每个请求的读取超时为 3 秒。

在大量节点超时的情况下，单次测速可能耗费约一分钟甚至更久。

测速和以下操作共用一个线程：

- 切换代理模式。
- 切换节点。
- 刷新控制器状态。
- 检测控制器是否还在线。

因此 UI 虽然还能响应鼠标，实际请求会长期排队。

另外，20 个节点之后的节点永远不会参与本次「全部测速」，测速结果又可能立即被随后 `/proxies` 的历史数据覆盖。

**修复建议**

使用独立测速任务，限制 4–6 个并发请求，支持取消和进度显示。控制器操作线程保持独立，测速结果按节点和代理组版本合并。

---

### M25. Clash 断开时弹窗状态被清除，但实际窗口没有关闭

**文件：** `src/clash.rs:167–174`、`src/main.rs:295–307、498–502`、`src/render.rs:935–959`

后台线程断开连接时执行：

```rust
st.clash_popup_open = false;
```

但不会调用：

```rust
ShowWindow(popup_hwnd, SW_HIDE);
```

后续即使触发 `hide_clash_popup()`，由于 `was_open` 已经为 false，也可能跳过真正的窗口隐藏。

弹窗渲染内容又始终写着「已连接」。

**实际表现**

打开代理列表后关闭 Clash，顶部按钮消失，但弹窗可能残留在桌面并停止刷新。

**修复建议**

后台线程只更新连接状态并投递事件，由 UI 线程负责实际关闭窗口。关闭操作应具备幂等性，不能完全依赖业务布尔值判断 HWND 是否可见。

---

## E. QQ 音乐 SMTC 与歌词

### M26. WinRT `.get()` 会阻塞整个媒体工作线程

**文件：** `src/media.rs:41–67、96–111、181`

每 600ms 都重新执行：

```rust
GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
    .ok()
    .and_then(|op| op.get().ok());
```

随后再次调用：

```rust
TryGetMediaPropertiesAsync()
    .and_then(|op| op.get().ok())
```

项目使用的 `windows 0.58.0` 中，`IAsyncOperation::get()` 会等待未完成的异步操作。[windows-rs 0.58.0 源码](https://github.com/microsoft/windows-rs/blob/0.58.0/crates/libs/windows/src/Windows/Foundation/mod.rs#L327)

**这不会直接阻塞主 UI 线程**，因为它运行在单独的媒体线程中。

但是当 SMTC 服务或媒体应用没有及时返回时：

- 歌词检测停止更新。
- 暂停、下一首命令无法处理。
- 旧歌曲可能持续显示。
- 当前循环没有明确的等待超时机制。

**修复建议**

- 使用 `RoInitialize(RO_INIT_MULTITHREADED)` 并检查初始化结果。
- 创建并复用 SessionManager。
- 订阅媒体、播放状态和时间轴变化事件。
- 对异步操作增加超时、取消和失败恢复。
- 保留低频轮询作为异常恢复机制。

---

### M27. QQ 音乐识别和媒体控制存在会话选择错误

**文件：** `src/media.rs:58–82、185–210`

当前识别条件：

```rust
lower.contains("qqmusic") || lower.contains("qq音乐")
```

这一判断不能直接认定为错误。已有公开实现使用 `QQMusic` 匹配 Windows SMTC 会话，常规桌面版的 `QQMusic.exe` 形式也能够被当前逻辑覆盖。[公开 Windows SMTC 使用案例](https://nuiziyyds.com/posts/music/)

但没有证据能够保证所有 QQ 音乐发行版本都使用完全相同的 `SourceAppUserModelId`。

当前可以确定的逻辑缺陷包括：

- 多个匹配会话时直接取第一个。
- 不优先选择正在播放的会话。
- 关闭「仅 QQ 音乐」后仍然优先选择暂停中的 QQ 音乐。
- 点击按钮后，命令在下一轮重新选择会话，可能控制另一个播放器。
- `TryTogglePlayPauseAsync()` 等操作没有等待实际执行结果。

**修复建议**

维护当前显示会话的稳定标识，命令绑定该会话，优先选择正在播放和当前活跃的匹配会话。对实际 Windows QQ 音乐版本记录脱敏后的 AppUserModelId，建立可配置识别列表。

---

### M28. 暂停和恢复播放时，歌词会发生明显跳动

**文件：** `src/media.rs:113–152`、`src/state.rs:82–96`

当前更新时间基准的条件只有：

```rust
if track_changed {
    ...
} else if pos_ms != last_position_ms {
    ...
}
```

播放状态变化不会主动重置时间基准。

而歌词位置计算依赖：

```rust
self.base_position_ms + self.last_sync.elapsed()
```

### 可复现的逻辑示例

假设播放器没有在暂停和恢复时更新 Position。

| 时间 | 实际播放位置 | 当前代码计算 |
|---|---:|---:|
| 初次同步 | 60 秒 | 60 秒 |
| 播放 5 秒 | 65 秒 | 65 秒 |
| 暂停 | 65 秒 | 60 秒 |
| 暂停 30 秒后恢复 | 65 秒 | 95 秒 |

此外，当前没有使用 SMTC 提供的 `LastUpdatedTime` 字段。这个字段用于表示当前时间轴数据最后一次更新的 UTC 时间。[微软时间轴说明](https://learn.microsoft.com/en-us/uwp/api/windows.media.control.globalsystemmediatransportcontrolssessiontimelineproperties.lastupdatedtime)

**修复建议**

建立完整播放时钟：

- 播放转暂停时冻结插值后的当前位置。
- 暂停转播放时重新设置 `last_sync`。
- 收到新时间轴时结合 `LastUpdatedTime` 修正。
- 区分正常播放、拖动进度和切歌。
- 支持播放速率。
- 有有效总时长时将播放位置限制在时长范围内。

---

### M29. 歌词异步加载存在切歌竞态、错误缓存和失败不重试

**文件：** `src/media.rs:128–168、170–178`、`src/lyrics.rs:75–89、99–126、166–185、198–220`

当前采用：

```rust
let track_key = format!("{}||{}", title, artist);
```

并在网络请求完成后判断歌曲名称是否一致。

这已经能够避免大部分 A → B 的旧歌词覆盖问题，但仍存在：

- A → B → A 时，第一次 A 的旧请求仍可能覆盖新请求。
- 歌名、歌手相同但不同版本、不同长度的歌曲共用缓存。
- 特殊字符统一替换为 `_`，不同歌曲可能产生相同文件名。
- 搜索结果直接取首个有同步歌词的候选，没有验证时长及歌曲版本。
- 网络失败返回空歌词后，当前歌曲不会再尝试加载。
- 快速切歌会不断创建独立系统线程。
- 空时间戳歌词被丢弃，间奏期间可能持续显示上一句。

**修复建议**

使用单调递增的 `track_generation`，歌词结果只允许写入对应版本。缓存键包含规范化的歌手、标题、时长和版本信息，增加有限并发、超时重试和错误缓存有效期。

当前歌词请求确实在独立线程中执行，连接和读取也设置了超时，**普通的网络失败不会直接卡住 UI 主线程**。

---

# 三、🟡 轻微问题及优化建议

| 编号 | 文件与行号 | 问题 | 具体修复方案 |
|---|---|---|---|
| L01 | `render.rs:285–316、848–881` | 每帧重新创建 7 个主栏画刷、8 个弹窗画刷 | 按 RenderTarget 缓存画刷，设备重建时一起重建 |
| L02 | `render.rs:219–232、1271–1283` | 重复 UTF-16 转换、文字布局测量和 COM 接口转换 | 缓存静态文字、字体布局和常用画刷接口，移除无必要的 `unwrap()` |
| L03 | `main.rs:118–123` | Mutex 没有显式关闭，且未检查创建失败，`Global\` 还可能影响其他登录会话 | 使用 RAII 管理 HANDLE，检查创建结果，按用户会话选择 `Local\` 或用户专属名称 |
| L04 | `main.rs:140–156` | 两个窗口类均未设置 `hCursor`，也没有处理 `WM_SETCURSOR` | 设置标准 `IDC_ARROW`，需要时在可点击区域显示手型 |
| L05 | `state.rs:159–169` | 默认空 RectF 在坐标 `(0,0)` 仍会判定命中 | 判断矩形宽高大于零，或将不存在的 HitZone 定义为 `Option<RectF>` |
| L06 | `sysinfo.rs:93–101、125–135、224–228` | 插电被当作充电，有线连接显示 Wi-Fi 图标，网卡切换可能产生异常速度峰值 | 使用 `BatteryFlag & 8` 判断充电，区分网络类型，按网卡 LUID 分别计算增量 |
| L07 | `autostart.rs:21–48、57–90` | 只判断注册表值存在，没有验证实际路径，删除失败仍返回成功 | 查询注册表真实值、比较 EXE 路径，使用 `RegCreateKeyExW`，更新后独立回读 |
| L08 | `installer.nsi:49–71` | 自启动和桌面快捷方式默认选中，升级取消勾选不清除旧项，可能遗留歌词缓存目录 | 使用 `Section /o` 配置默认选项，升级时同步现有状态，卸载时明确是否保留用户缓存和设置 |

L06 中的电池状态可以参考微软的 [SYSTEM_POWER_STATUS 定义](https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-system_power_status)。L08 的默认选中行为见 [NSIS Section 文档](https://nsis.sourceforge.io/Docs/Chapter4.html)。

---

# 四、专项核查结果：哪些地方目前是正确的

以下是本次重点检查后，没有发现明确错误，或者容易被误报的部分。

## 1. 内存和句柄泄漏

| 检查对象 | 文件及行号 | 结论 |
|---|---|---|
| `OpenProcess` | `sysinfo.rs:154–166` | ✅ 已执行 `CloseHandle` |
| `GetIfTable2` | `sysinfo.rs:112–138` | ✅ 已执行 `FreeMibTable` |
| 注册表读取句柄 | `autostart.rs:26–47` | ✅ 已执行 `RegCloseKey` |
| 注册表写入句柄 | `autostart.rs:57–93` | ✅ 已执行 `RegCloseKey` |
| `CreatePopupMenu` | `tray.rs:98–148` | ✅ 正常路径执行 `DestroyMenu` |
| `CreateSolidColorBrush` | `render.rs:285–316` | ✅ Rust COM 包装器离开作用域自动释放 |
| `CreateTextLayout` | `render.rs:225–230` | ✅ 自动释放 |
| `CreateMutexW` | `main.rs:120` | ⚠️ 缺少显式关闭，但每个进程只创建一次 |
| 歌词加载线程 | `media.rs:161–167` | ⚠️ 快速切歌存在短期线程堆积 |
| AppBar 注册 | `appbar.rs:110–114` | ⚠️ 正常 Drop 路径存在，异常终止无法保证执行 |

**没有发现每帧必然累积 Direct2D COM 对象的明确泄漏。**

每帧创建画刷确实会带来性能损耗，但与持续增长的资源泄漏需要区分。

Mutex 也会在进程结束后由系统回收。[CreateMutexW 官方文档](https://learn.microsoft.com/en-us/windows/win32/api/synchapi/nf-synchapi-createmutexw)

---

## 2. Clash 中文和 emoji 节点名称编码

**文件：** `src/clash.rs:349–355、407–415`

当前写法：

```rust
let enc_group = urlencoding::encode(&group);
```

```rust
req.send_json(serde_json::json!({
    "name": node
}));
```

这部分总体正确。

| 数据 | 当前处理 | 结果 |
|---|---|---|
| 中文代理组 | URL 编码 | ✅ |
| emoji 代理组 | UTF-8 URL 编码 | ✅ |
| 测速节点名称 | URL 编码 | ✅ |
| 切换节点请求体 | 原始字符串交给 JSON 序列化 | ✅ |
| 名称包含空格、`#`、`&` | URL 编码 | ✅ |
| 名称包含 ` · ` | 字符串拆分或前缀判断 | ⚠️ 存在名称歧义 |

Mihomo 代理路由也会对路径参数进行解码。[Mihomo 路由处理](https://github.com/MetaCubeX/mihomo/blob/Meta/hub/route/common.go#L20-L27)

需要注意的是：

```rust
current_node = format!("{} · {}", current_node, resolved);
```

当前底层节点名称和界面展示名称混在了同一个字段。

建议分别保存 `selected_node`、`resolved_node` 和最终展示文本，避免通过拆分字符串还原实际节点名称。

---

## 3. 自动启动注册表路径

**文件：** `src/autostart.rs:11–12、69–84`、`installer.nsi:49–51`

两处使用一致的注册表位置：

```text
HKEY_CURRENT_USER
└── Software
    └── Microsoft
        └── Windows
            └── CurrentVersion
                └── Run
                    └── WinMacBar
```

程序路径也正确添加了双引号，能够处理包含空格的安装路径。

Rust 写入的 UTF-16 字节数包含结尾的空字符。

**注册表路径、值名称、基本写入方式均正确。**

需要完善的是启动项实际路径验证、删除错误处理和安装升级选项同步。

---

## 4. 现有 Windows 发行包

本次额外对现有发行包进行了只读检查，没有解压写入磁盘，也没有执行 EXE。

| 检查项 | 结果 |
|---|---|
| `WinMacBar.exe` | Windows x86-64 GUI 程序 |
| 顶部栏程序大小 | 1,927,168 字节 |
| `WinMacBar-Portable-x64.zip` | 包含主程序和 README |
| 便携版主程序与 Release EXE | ✅ 逐字节一致 |
| NSIS 安装器内嵌主程序与 Release EXE | ✅ 逐字节一致 |
| NSIS 中文组件文本 | ✅ 存在 |
| PE 导入表中的 MinGW 额外运行库 | 未发现 `libgcc`、`libwinpthread` 等额外 DLL 依赖 |
| 现有 Release 构建记录 | 5 个警告，未发现构建错误记录 |

安装器本身是 32 位 NSIS 启动程序，内部安装的应用程序是 64 位。这种组合正常，不构成 Windows 11 x64 安装故障。

现有构建记录中的警告包括未使用的 `TestCurrentDelay`、`PrevTrack`、`node_type`，以及两处未处理的 BOOL 返回值。

---

# 五、建议修复顺序

如果接下来准备进行正式修复，我建议严格按照下面的顺序推进。

| 优先级 | 修复内容 | 对应问题 |
|---|---|---|
| **P0-1** | 重构窗口过程，彻底解决 RefCell 重入崩溃 | S01 |
| **P0-2** | 修复弹窗数学边界和配置覆盖 | S03、S04 |
| **P0-3** | 增加正常退出协议，修复安装卸载清理 | S05 |
| **P0-4** | 支持 Clash Verge Rev Named Pipe | S02 |
| **P1-1** | 统一 Direct2D DPI、物理像素和命中坐标 | M06–M10 |
| **P1-2** | 重构 AppBar 和全屏可见性状态 | M11–M17 |
| **P1-3** | 增加 Acrylic 降级与设备丢失恢复 | M01–M05 |
| **P1-4** | 修复 Clash 控制器、代理组和流量重连 | M18–M25 |
| **P1-5** | 修复 SMTC 会话、播放时钟和歌词竞态 | M26–M29 |
| **P2** | 资源缓存、系统信息和安装体验优化 | L01–L08 |

---

# 六、Windows 11 实机验收清单

完成修复后，建议至少通过以下测试再发布。

| 测试场景 | 验收标准 |
|---|---|
| 冷启动、重复启动 | 没有闪退，仅存在一个有效实例 |
| 连续操作顶部菜单 50 次 | 无崩溃，无菜单残留 |
| 连续打开关闭 Clash 弹窗 50 次 | 无崩溃，所有按钮命中准确 |
| 弹窗打开后 Alt+F4 | 正常关闭，并可再次打开 |
| 125%、150%、200% 缩放 | 文字清晰，状态栏和鼠标热点一致 |
| 100% 与 150% 双显示器 | 热切换后正确重新布局 |
| 1366×768 高缩放 | 弹窗不超出屏幕，底部功能可操作 |
| 关闭 Windows 透明效果 | 保持可读的深色背景 |
| 浏览器最大化 | 标签页不被顶部栏遮挡 |
| 浏览器 F11、全屏视频 | 自动隐藏和恢复，无残留占位 |
| 独占全屏、无边框全屏游戏 | 不遮挡，不频繁闪烁，不抢焦点 |
| 游戏过程中 Alt+Tab | 状态正常恢复 |
| Explorer 重启 | 托盘和 AppBar 占位全部恢复 |
| Clash Rev 仅 Named Pipe | 可以发现控制器、读取流量和操作节点 |
| Clash 重启或切换核心 | 自动重新连接，旧流量及时清零 |
| 中文、emoji、特殊字符节点 | 节点切换后 API 独立回读一致 |
| 测速期间切换节点 | 控制命令不会被测速长期阻塞 |
| QQ 音乐连续切歌 | 不出现旧歌曲歌词覆盖 |
| 暂停 30 秒后继续 | 歌词不发生明显时间跳跃 |
| 断网、恢复网络 | UI 正常，歌词可以重试 |
| 正常退出、覆盖安装、卸载 | 工作区恢复，托盘消失，启动项符合选择 |
| 连续运行 8 小时 | 内存、线程数、句柄数无持续异常增长 |

---

**最终判断：当前版本可以确认已经成功产出了 Windows x64 可执行文件，但尚不具备稳定发布条件。**

尤其是 **S01 消息重入崩溃**，很可能导致用户能够看到顶部状态栏，却在第一次点击菜单、打开 Clash 或进入全屏时直接闪退。这个问题的修复价值高于当前所有视觉优化。

本次为源码、上游接口及已有二进制产物的只读审查。当前环境是 macOS，没有实际启动 Windows EXE，因此 Acrylic 最终视觉效果、具体 QQ 音乐版本的 AppUserModelId、不同显卡驱动表现及真实游戏兼容性仍需 Windows 11 实机验证。

**未修改任何源码、安装脚本或发行包。**