//! Ignoring Ctrl-C while a program is profiled.

/// While it lives, this process ignores SIGINT.
///
/// Ctrl-C reaches the program and this process together. The program ends by it, and this process
/// has to stay to write the profile (`[cmd.profile]`: however the program ends).
pub(super) struct Ignore {
    #[cfg(unix)]
    previous: usize,
}

#[cfg(unix)]
mod c {
    pub const SIGINT: i32 = 2;
    pub const SIG_IGN: usize = 1;
    pub const SIG_ERR: usize = usize::MAX;

    unsafe extern "C" {
        /// `signal` of POSIX. A handler is a pointer or one of the constants above.
        pub safe fn signal(signal: i32, handler: usize) -> usize;
    }
}

impl Ignore {
    pub(super) fn start() -> Ignore {
        Ignore {
            #[cfg(unix)]
            previous: c::signal(c::SIGINT, c::SIG_IGN),
        }
    }
}

impl Drop for Ignore {
    fn drop(&mut self) {
        #[cfg(unix)]
        if self.previous != c::SIG_ERR {
            c::signal(c::SIGINT, self.previous);
        }
    }
}
