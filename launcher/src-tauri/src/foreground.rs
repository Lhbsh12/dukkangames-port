//! Whether the launcher is in front. What only its page shows waits while a game is.

#[cfg(windows)]
pub fn is_ours() -> bool {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetForegroundWindow() -> isize;
        fn GetWindowThreadProcessId(window: isize, process: *mut u32) -> u32;
    }
    let mut process = 0;
    // SAFETY: a place for the answer, which stays as it is where there is no window, or one that is gone by now.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut process) };
    process == std::process::id()
}

#[cfg(not(windows))]
pub fn is_ours() -> bool {
    true
}
