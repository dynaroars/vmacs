use std::io::{self, Write};
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicBool, Ordering};

static RESIZED: AtomicBool = AtomicBool::new(false);

extern "C" fn handle_sigwinch(_: libc::c_int) {
    RESIZED.store(true, Ordering::SeqCst);
}

pub enum ReadByte {
    Byte(u8),
    Timeout,
    Resized,
    Eof,
}

pub struct Terminal {
    orig: libc::termios,
}

impl Terminal {
    pub fn new() -> io::Result<Self> {
        unsafe {
            libc::setlocale(libc::LC_CTYPE, c"".as_ptr());
        }
        let mut orig = MaybeUninit::<libc::termios>::uninit();
        if unsafe { libc::tcgetattr(libc::STDIN_FILENO, orig.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let orig = unsafe { orig.assume_init() };
        let mut raw = orig;
        unsafe { libc::cfmakeraw(&mut raw) };

        if unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSAFLUSH, &raw) } != 0 {
            return Err(io::Error::last_os_error());
        }

        unsafe {
            let mut sa: libc::sigaction = std::mem::zeroed();
            sa.sa_sigaction = handle_sigwinch as *const () as usize;
            sa.sa_flags = 0; // no SA_RESTART so poll() wakes on SIGWINCH
            libc::sigemptyset(&mut sa.sa_mask);
            libc::sigaction(libc::SIGWINCH, &sa, std::ptr::null_mut());
        }

        let term = Self { orig };
        term.write_str("\x1b[?1049h\x1b[?1000h\x1b[?1006h\x1b[2J\x1b[H");
        Ok(term)
    }

    pub fn size(&self) -> (usize, usize) {
        let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
        let ok = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut ws) } == 0;
        let rows = if ok && ws.ws_row > 2 {
            ws.ws_row as usize
        } else {
            24
        };
        let cols = if ok && ws.ws_col > 1 {
            ws.ws_col as usize
        } else {
            80
        };
        (rows, cols)
    }

    pub fn take_resized(&self) -> bool {
        RESIZED.swap(false, Ordering::SeqCst)
    }

    pub fn read_byte(&self, timeout_ms: i32) -> ReadByte {
        loop {
            if self.take_resized() {
                return ReadByte::Resized;
            }
            let mut pfd = libc::pollfd {
                fd: libc::STDIN_FILENO,
                events: libc::POLLIN,
                revents: 0,
            };
            let ret = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
            if ret < 0 {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted {
                    if self.take_resized() {
                        return ReadByte::Resized;
                    }
                    continue;
                }
                return ReadByte::Eof;
            }
            if ret == 0 {
                return ReadByte::Timeout;
            }
            let mut b: u8 = 0;
            let n = unsafe { libc::read(libc::STDIN_FILENO, &mut b as *mut u8 as *mut _, 1) };
            if n <= 0 {
                return ReadByte::Eof;
            }
            return ReadByte::Byte(b);
        }
    }

    pub fn flush_input(&self) {
        while matches!(self.read_byte(0), ReadByte::Byte(_)) {}
    }

    pub fn write_str(&self, s: &str) {
        let mut out = io::stdout().lock();
        let _ = out.write_all(s.as_bytes());
        let _ = out.flush();
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        self.write_str("\x1b[?1006l\x1b[?1000l\x1b[?25h\x1b[0m\x1b[?1049l");
        unsafe {
            libc::tcsetattr(libc::STDIN_FILENO, libc::TCSAFLUSH, &self.orig);
        }
    }
}
