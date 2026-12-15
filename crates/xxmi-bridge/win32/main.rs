#![no_std]
#![no_main]

mod cmdline;

use core::ffi::c_void;
use core::mem;
use core::panic::PanicInfo;
use core::ptr;
use core::slice;

use cmdline::{ERR_BAD_ARGS, WideBuf, Win32CmdParser, parse_wide_u32, wide_eq_ascii};

type Handle = *mut c_void;

const STD_OUTPUT_HANDLE: u32 = (-11i32) as u32;
const INVALID_HANDLE_VALUE: Handle = (-1isize) as Handle;

const ERR_LOAD_LIBRARY: u32 = 10;
const ERR_PROC_ADDR: u32 = 11;
const ERR_HOOK_LIBRARY: u32 = 12;
const ERR_WAIT_INJECTION: u32 = 13;

type HookLibraryFn = unsafe extern "C" fn(*const u16, *mut Handle, *mut Handle) -> i32;
type WaitForInjectionFn = unsafe extern "C" fn(*const u16, *const u16, i32) -> i32;
type UnhookLibraryFn = unsafe extern "C" fn(*mut Handle, *mut Handle) -> i32;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCommandLineW() -> *const u16;
    fn lstrlenW(s: *const u16) -> i32;
    fn GetStdHandle(n_std_handle: u32) -> Handle;
    fn WriteFile(h: Handle, buf: *const u8, len: u32, written: *mut u32, ov: *mut c_void) -> i32;
    fn FlushFileBuffers(h: Handle) -> i32;
    fn LoadLibraryW(lp_lib_file_name: *const u16) -> Handle;
    fn GetProcAddress(h_module: Handle, lp_proc_name: *const u8) -> *const c_void;
    fn FreeLibrary(h_lib_module: Handle) -> i32;
    fn ExitProcess(code: u32) -> !;
}

// Keep all large buffers in .bss to avoid __chkstk stack probes under /NODEFAULTLIB.
static mut ARG_LOADER: WideBuf<1024> = WideBuf::new();
static mut ARG_DLL: WideBuf<1024> = WideBuf::new();
static mut ARG_TARGET: WideBuf<512> = WideBuf::new();
static mut ARG_TIMEOUT: WideBuf<64> = WideBuf::new();
static mut SCRATCH: WideBuf<1024> = WideBuf::new();

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    unsafe { ExitProcess(1) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn memset(dst: *mut u8, val: i32, count: usize) -> *mut u8 {
    let mut i = 0;
    while i < count {
        unsafe { ptr::write_volatile(dst.add(i), val as u8) };
        i += 1;
    }
    dst
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn memcpy(dst: *mut u8, src: *const u8, count: usize) -> *mut u8 {
    let mut i = 0;
    while i < count {
        unsafe { ptr::write_volatile(dst.add(i), ptr::read_volatile(src.add(i))) };
        i += 1;
    }
    dst
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn memmove(dst: *mut u8, src: *const u8, count: usize) -> *mut u8 {
    if (dst as usize) <= (src as usize) {
        let mut i = 0;
        while i < count {
            unsafe { ptr::write_volatile(dst.add(i), ptr::read_volatile(src.add(i))) };
            i += 1;
        }
    } else {
        let mut i = count;
        while i > 0 {
            i -= 1;
            unsafe { ptr::write_volatile(dst.add(i), ptr::read_volatile(src.add(i))) };
        }
    }
    dst
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn memcmp(a: *const u8, b: *const u8, count: usize) -> i32 {
    let mut i = 0;
    while i < count {
        let av = unsafe { ptr::read_volatile(a.add(i)) };
        let bv = unsafe { ptr::read_volatile(b.add(i)) };
        if av != bv {
            return i32::from(av) - i32::from(bv);
        }
        i += 1;
    }
    0
}

unsafe fn write_stdout(msg: &[u8]) {
    unsafe {
        let h_out = GetStdHandle(STD_OUTPUT_HANDLE);
        if h_out.is_null() || h_out == INVALID_HANDLE_VALUE {
            return;
        }
        let mut written = 0u32;
        WriteFile(
            h_out,
            msg.as_ptr(),
            msg.len() as u32,
            &mut written,
            ptr::null_mut(),
        );
        FlushFileBuffers(h_out);
    }
}

unsafe fn write_i32_line(prefix: &[u8], val: i32) {
    let mut buf = [0u8; 64];
    let mut pos = 0usize;
    while pos < prefix.len() && pos < 48 {
        buf[pos] = prefix[pos];
        pos += 1;
    }
    let mut v = val as i64;
    if v < 0 {
        buf[pos] = b'-';
        pos += 1;
        v = -v;
    }
    let mut digits = [0u8; 16];
    let mut dlen = 0usize;
    if v == 0 {
        digits[0] = b'0';
        dlen = 1;
    } else {
        while v > 0 && dlen < digits.len() {
            digits[dlen] = b'0' + (v % 10) as u8;
            dlen += 1;
            v /= 10;
        }
    }
    while dlen > 0 && pos < 62 {
        dlen -= 1;
        buf[pos] = digits[dlen];
        pos += 1;
    }
    buf[pos] = b'\n';
    pos += 1;
    unsafe { write_stdout(&buf[..pos]) };
}

#[unsafe(no_mangle)]
pub extern "system" fn mainCRTStartup() -> ! {
    unsafe {
        let raw_ptr = GetCommandLineW();
        if raw_ptr.is_null() {
            ExitProcess(ERR_BAD_ARGS);
        }
        let raw_len_i32 = lstrlenW(raw_ptr);
        if raw_len_i32 <= 0 {
            ExitProcess(ERR_BAD_ARGS);
        }
        let raw_slice = slice::from_raw_parts(raw_ptr, raw_len_i32 as usize);
        let mut parser = Win32CmdParser::new(raw_slice);

        let arg_loader = &mut *ptr::addr_of_mut!(ARG_LOADER);
        let arg_dll = &mut *ptr::addr_of_mut!(ARG_DLL);
        let arg_target = &mut *ptr::addr_of_mut!(ARG_TARGET);
        let arg_timeout = &mut *ptr::addr_of_mut!(ARG_TIMEOUT);
        let scratch = &mut *ptr::addr_of_mut!(SCRATCH);

        // Skip argv[0].
        if parser.next_arg(scratch).is_err() {
            ExitProcess(ERR_BAD_ARGS);
        }

        loop {
            match parser.next_arg(scratch) {
                Ok(true) => {}
                Ok(false) => break,
                Err(code) => ExitProcess(code),
            }
            if wide_eq_ascii(scratch.as_slice(), "--loader") {
                match parser.next_arg(arg_loader) {
                    Ok(true) => {}
                    Ok(false) => ExitProcess(ERR_BAD_ARGS),
                    Err(code) => ExitProcess(code),
                }
            } else if wide_eq_ascii(scratch.as_slice(), "--dll") {
                match parser.next_arg(arg_dll) {
                    Ok(true) => {}
                    Ok(false) => ExitProcess(ERR_BAD_ARGS),
                    Err(code) => ExitProcess(code),
                }
            } else if wide_eq_ascii(scratch.as_slice(), "--target") {
                match parser.next_arg(arg_target) {
                    Ok(true) => {}
                    Ok(false) => ExitProcess(ERR_BAD_ARGS),
                    Err(code) => ExitProcess(code),
                }
            } else if wide_eq_ascii(scratch.as_slice(), "--timeout") {
                match parser.next_arg(arg_timeout) {
                    Ok(true) => {}
                    Ok(false) => ExitProcess(ERR_BAD_ARGS),
                    Err(code) => ExitProcess(code),
                }
            } else {
                ExitProcess(ERR_BAD_ARGS);
            }
        }

        if arg_loader.is_empty() || arg_dll.is_empty() || arg_target.is_empty() {
            write_stdout(b"XXMI_ERR:BAD_ARGS\n");
            ExitProcess(ERR_BAD_ARGS);
        }

        let timeout_secs: i32 = if arg_timeout.is_empty() {
            60
        } else {
            match parse_wide_u32(arg_timeout.as_slice()) {
                Some(v) if v >= 1 && v <= 600 => v as i32,
                _ => 60,
            }
        };

        let loader = LoadLibraryW(arg_loader.as_ptr());
        if loader.is_null() {
            write_stdout(b"XXMI_ERR:LoadLibraryW\n");
            ExitProcess(ERR_LOAD_LIBRARY);
        }

        let hook_addr = GetProcAddress(loader, b"HookLibrary\0".as_ptr());
        let wait_addr = GetProcAddress(loader, b"WaitForInjection\0".as_ptr());
        let unhook_addr = GetProcAddress(loader, b"UnhookLibrary\0".as_ptr());
        if hook_addr.is_null() || wait_addr.is_null() || unhook_addr.is_null() {
            write_stdout(b"XXMI_ERR:GetProcAddress\n");
            FreeLibrary(loader);
            ExitProcess(ERR_PROC_ADDR);
        }

        let hook_library: HookLibraryFn = mem::transmute(hook_addr);
        let wait_for_injection: WaitForInjectionFn = mem::transmute(wait_addr);
        let unhook_library: UnhookLibraryFn = mem::transmute(unhook_addr);

        let mut hook: Handle = ptr::null_mut();
        let mut mutex: Handle = ptr::null_mut();

        let hook_rc = hook_library(arg_dll.as_ptr(), &mut hook, &mut mutex);
        if hook_rc != 0 {
            write_i32_line(b"XXMI_ERR:HookLibrary=", hook_rc);
            let _ = unhook_library(&mut hook, &mut mutex);
            FreeLibrary(loader);
            ExitProcess(ERR_HOOK_LIBRARY);
        }

        write_stdout(b"XXMI_HOOK_READY\n");

        let wait_rc = wait_for_injection(arg_dll.as_ptr(), arg_target.as_ptr(), timeout_secs);
        let _ = unhook_library(&mut hook, &mut mutex);
        FreeLibrary(loader);

        if wait_rc != 0 {
            write_stdout(b"XXMI_ERR:WaitForInjection\n");
            ExitProcess(ERR_WAIT_INJECTION);
        }

        write_stdout(b"XXMI_INJECTED\n");
        ExitProcess(0);
    }
}
