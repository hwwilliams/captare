//! macOS's Screen Recording permission. Without it a screenshot shows only the wallpaper and
//! Captare's own windows, so nothing is captured. Other systems ask where they capture.

/// The permission is missing, so nothing was captured.
#[derive(Debug, thiserror::Error)]
#[error("Captare may not record the screen. Allow it in System Settings > Privacy & Security > Screen & System Audio Recording, then quit Captare and open it again")]
pub struct ScreenRecordingRefused;

/// Whether the screen may be captured. macOS tells a change only to a Captare started after it.
pub fn screen_recording_allowed() -> bool {
    #[cfg(target_os = "macos")]
    {
        // SAFETY: a plain query without arguments.
        unsafe { crate::macos::CGPreflightScreenCaptureAccess() }
    }
    #[cfg(not(target_os = "macos"))]
    {
        true
    }
}

/// Open the page of System Settings where the permission is given.
pub fn open_screen_recording_settings() -> anyhow::Result<()> {
    #[cfg(target_os = "macos")]
    {
        let status = std::process::Command::new("/usr/bin/open").arg("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture").status()?;
        anyhow::ensure!(status.success(), "System Settings didn't open: {status}");
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        anyhow::bail!("only macOS has this setting")
    }
}
