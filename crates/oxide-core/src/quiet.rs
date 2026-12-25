//! Starting helper programs without a console window. The desktop app has no console of its
//! own, so on Windows every command line program it starts would otherwise open one.

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub trait Quiet: Sized {
    /// Keeps the program's console window hidden. Programs with real windows are not affected.
    fn quiet(self) -> Self;
}

impl Quiet for std::process::Command {
    #[allow(unused_mut)]
    fn quiet(mut self) -> Self {
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut self, CREATE_NO_WINDOW);
        self
    }
}

impl Quiet for tokio::process::Command {
    #[allow(unused_mut)]
    fn quiet(mut self) -> Self {
        #[cfg(windows)]
        self.creation_flags(CREATE_NO_WINDOW);
        self
    }
}
