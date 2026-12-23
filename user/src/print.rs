use core::fmt::{self, Write};

const WRITE_MAX: usize = 256;

pub(crate) struct PrintBuffer {
    buf: [u8; WRITE_MAX],
    len: usize,
}

impl PrintBuffer {
    pub fn new() -> Self {
        Self {
            buf: [0; WRITE_MAX],
            len: 0,
        }
    }

    pub fn flush(&mut self) {
        if self.len == 0 {
            return;
        }

        let result = crate::syscall(crate::SYS_WRITE, self.buf.as_ptr() as usize, self.len);
        assert_eq!(result, self.len as isize, "failed to write");
        self.len = 0;
    }

    pub fn push_bytes(&mut self, bytes: &[u8]) -> fmt::Result {
        let end = self.len.checked_add(bytes.len()).ok_or(fmt::Error)?;

        if end > self.buf.len() {
            return Err(fmt::Error);
        }

        self.buf[self.len..end].copy_from_slice(bytes);
        self.len = end;

        Ok(())
    }
}

impl Write for PrintBuffer {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.push_bytes(s.as_bytes())
    }
}

pub fn _print(args: fmt::Arguments) {
    let mut buffer = PrintBuffer::new();
    buffer.write_fmt(args).expect("print buffer overflow");
    buffer.flush();
}

#[macro_export]
macro_rules! print {
    ($($arg:tt)*) => {
        $crate::print::_print(core::format_args!($($arg)*))
    };
}

#[macro_export]
macro_rules! println {
    () => {
        $crate::print!("\n")
    };
    ($fmt:literal $(, $arg:expr)* $(,)?) => {
        $crate::print!(concat!($fmt, "\n") $(, $arg)*)
    };
}
