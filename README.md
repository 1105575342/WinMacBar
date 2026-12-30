# WinMacBar v1.0.4 使用说明书

WinMacBar 是一款专为 **Windows 11 x64** 打造的轻量级 macOS 风格顶部状态栏，采用纯 Rust + Win32 + Direct2D/DirectWrite + Windows 11 原生 Acrylic 毛玻璃构建，单文件绿色运行、极低资源占用。

---

## 一、快速安装与启动

提供两种安装方式（功能完全一致，任选其一）：

1. **安装程序版（推荐）**：`WinMacBar-Setup-x64.exe`（约 1 MB）
   - 双击安装，支持勾选**开机自动启动**与**桌面快捷方式**，并自带标准卸载程序。
   - 若 Windows SmartScreen 首次提示“未知发布者”，点击**更多信息 -> 仍要运行**即可。
2. **绿色便携版**：`WinMacBar-Portable-x64.zip`（约 1 MB）
   - 解压到任意文件夹，双击 `WinMacBar.exe` 直接运行。
   - 如需开机自启，启动后右键右下角系统托盘图标 -> 勾选**开机自启动**。

> **免依赖说明**：程序 100% 仅依赖 Windows 11 系统内置 DLL，无需安装 .NET、VC++ 运行库或 WebView2。

---

## 二、界面布局与操作指南

顶部状态栏默认高度 `32px`（随系统 125%/150%/200% DPI 自动清晰缩放），通过原生 `AppBar` 机制预留屏幕顶部空间：Chrome、Edge 等浏览器和桌面软件最大化时会自动贴在状态栏下方，**不会遮挡浏览器标签页**。

### 1. 左侧区域
- **左上角圆点按钮**：左键点击弹出快捷菜单（开机自启动开关、显示/隐藏状态栏、仅 QQ 音乐显示歌词开关、切换网速来源、打开配置文件、重载配置、退出）。
- **活动应用名**：类似 macOS 顶部栏，实时显示当前前台窗口程序名称（如 `Chrome`、`VS Code`、`微信`、`桌面`）。
- 默认已隐藏 CPU、RAM 与电量图标（更适合插电台式机与使用微星小飞机的玩家；如需开启可在 `config.json` 中自行打开）。

### 2. 中右侧：QQ 音乐实时歌词（未开自动隐藏）
- **自动显隐**：仅当 **QQ 音乐** 正在运行/播放时出现；关闭 QQ 音乐后彻底隐藏，不占空间。
- **反作弊安全**：采用 Windows 原生 SMTC + 在线 LRC 本地缓存（缓存于 `%LOCALAPPDATA%\WinMacBar\lyrics_cache`），**完全不读取 QQ 音乐进程内存**，对腾讯 ACE、Vanguard 等游戏反作弊 100% 安全。
- **交互操作**：
  - **鼠标悬停歌词**：自动切换为矢量 **上一首 `|<` · 播放/暂停 `▷/||` · 下一首 `>|`** 控制按钮，移开恢复滚动歌词。
  - 歌词支持青绿色卡拉 OK 进度高亮；无歌词的曲目自动回退显示 `歌名 - 歌手`。
  - 如想支持网易云音乐、Spotify 等其他播放器，可在托盘菜单取消勾选“仅 QQ 音乐运行时显示歌词”。

### 3. 右侧区域：Clash Verge + 实时网速 + 系统状态
- **Clash Verge 胶囊（未开自动隐藏）**：
  - 自动发现 Clash Verge Rev 默认 **Named Pipe (`\\.\pipe\verge-mihomo`)** 以及本地 HTTP 控制器（`clash-verge.yaml` / `verge.yaml` / `9097` / `9090`）。
  - 顶部双行紧凑显示实时上下行网速（`↑ / ↓`）；未启动 Clash 时会自动隐藏 Clash 胶囊，仅保留简洁的整机实时网速。
  - **点击小狐狸胶囊**弹出仿 macOS Shadowrocket 毛玻璃下拉菜单：
    - **打开 Clash Verge**：快速拉起主界面
    - **系统代理一键开关**：实时切换 Windows 系统代理（`ProxyEnable` + WinINet 广播刷新），顶部小狐狸图标随代理开/关实时在**亮橙色**与**灰色**间切换，且自动与 Clash Verge 主界面同步状态
    - **当前节点状态**：显示已连接节点名与代理状态
    - **路由模式一键切换**：`规则模式` / `全局代理` / `直连模式`
    - **服务器节点列表**：支持鼠标滚轮翻页，点击任意节点立即切换，右侧显示节点延迟（ms）
    - **连通性测试**：后台独立线程测速，不卡界面、不阻塞切节点
    - **切换速度视图**：一键在“Clash 代理流量”与“整机物理网卡”之间切换
    - 按 `Esc` 或点击菜单外部自动收起
- **Wi-Fi / 控制中心 / 日历时间（均可点击）**：
  - 点击 **Wi-Fi 图标** 拉起 Windows 11 网络连接面板（`ms-availablenetworks:`）
  - 点击 **双开关控制中心图标** 触发 `Win+A` 拉起 Windows 11 原生快速设置（Wi-Fi、蓝牙、音量、专注模式等）
  - 点击 **中文日期时间** 触发 `Win+N` 拉起 Windows 11 原生日历与通知中心

### 4. 打游戏自动隐藏
- 检测到主屏进入**独占全屏游戏（DX11/DX12/Vulkan）**、**无边框全屏游戏**或 **F11 全屏视频**时，状态栏自动降低层级并隐藏；切回桌面或退出游戏后自动恢复。

---

## 三、自定义配置（`config.json`）

首次运行会自动创建配置文件：`%APPDATA%\WinMacBar\config.json`（可在托盘右键 -> **打开配置文件** 直接编辑，改完点 **重新加载配置** 即刻生效）：

```json
{
  "bar_height": 32,
  "bg_alpha": 145,
  "clash_url": "",
  "clash_secret": "",
  "clash_group": "",
  "speed_source": "system",
  "qq_music_only": true,
  "show_cpu_mem": true,
  "show_active_app": true,
  "show_battery": true,
  "auto_hide_fullscreen": true,
  "lyric_offset_ms": 0
}
```

常用配置项说明：
- `bar_height`：状态栏逻辑高度（24–64，默认 32）。
- `bg_alpha`：毛玻璃深色叠加透明度（0–255，越大越深，默认 145）。
- `clash_url` / `clash_secret`：默认留空自动发现；如果你自定义了 Clash 端口或便携版路径，可手动填如 `"http://127.0.0.1:9097"` 或 `"\\\\.\\pipe\\verge-mihomo"`。
- `clash_group`：默认自动选择非 GLOBAL 的主节点组；可手动指定如 `"节点选择"`。
- `lyric_offset_ms`：歌词提前/延后微调（毫秒，正数提前、负数延后）。

> 如果配置文件不小心写错 JSON 语法，程序会保留原文件绝不覆盖，并沿用上一次有效配置。

---

## 四、后续如何修改和重新打包（macOS）

源码位于本目录的 `app/` 文件夹下。修改任意 `.rs` 文件后，只需一条 Docker 命令即可在 20 秒内重新出包：

```bash
docker run --rm \
  -v /Users/z.z/工作/日常/win-macbar/app:/work \
  -v win-macbar-cargo-cache:/usr/local/cargo/registry \
  win-macbar-builder sh -c "cargo build --release --target x86_64-pc-windows-gnu && mkdir -p dist && makensis installer.nsi && zip -j dist/WinMacBar-Portable-x64.zip target/x86_64-pc-windows-gnu/release/WinMacBar.exe README.txt"
```
