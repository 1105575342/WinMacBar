#[cfg(windows)]
pub mod win {
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
    };

    struct ComGuard(bool);
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe {
                    CoUninitialize();
                }
            }
        }
    }

    fn with_endpoint_volume<R>(f: impl FnOnce(&IAudioEndpointVolume) -> R) -> Option<R> {
        unsafe {
            // Pair CoInitializeEx with RAII CoUninitialize to guarantee zero COM refcount leaks
            let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let _guard = ComGuard(hr.is_ok());
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
            let ep: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).ok()?;
            Some(f(&ep))
        }
    }

    pub fn get_volume_and_mute() -> (f32, bool) {
        with_endpoint_volume(|ep| unsafe {
            let vol = ep
                .GetMasterVolumeLevelScalar()
                .unwrap_or(0.5)
                .clamp(0.0, 1.0);
            let muted = ep.GetMute().map(|b| b.as_bool()).unwrap_or(false);
            (vol, muted)
        })
        .unwrap_or((0.5, false))
    }

    pub fn set_volume(level: f32) -> bool {
        let clamped = level.clamp(0.0, 1.0);
        with_endpoint_volume(|ep| unsafe {
            if clamped > 0.005 {
                let _ = ep.SetMute(false, std::ptr::null());
            }
            ep.SetMasterVolumeLevelScalar(clamped, std::ptr::null())
                .is_ok()
        })
        .unwrap_or(false)
    }

    pub fn toggle_mute() -> Option<bool> {
        with_endpoint_volume(|ep| unsafe {
            let cur = ep.GetMute().map(|b| b.as_bool()).unwrap_or(false);
            let next = !cur;
            let _ = ep.SetMute(next, std::ptr::null());
            next
        })
    }
}

#[cfg(not(windows))]
pub mod win {
    pub fn get_volume_and_mute() -> (f32, bool) {
        (0.5, false)
    }
    pub fn set_volume(_level: f32) -> bool {
        false
    }
    pub fn toggle_mute() -> Option<bool> {
        None
    }
}
