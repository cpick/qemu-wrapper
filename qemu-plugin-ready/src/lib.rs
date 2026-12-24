#![deny(
    unsafe_op_in_unsafe_fn,
    warnings,
    clippy::all,
    clippy::as_conversions,
    clippy::multiple_unsafe_ops_per_block,
    clippy::undocumented_unsafe_blocks,
    clippy::unnecessary_safety_comment,
    clippy::unnecessary_safety_doc
)]
#![warn(clippy::pedantic)]

use anyhow::{Context, Result, bail, ensure};
use std::os::fd::RawFd;

const TARGET: &str = "x86_64"; // must match OPCODE instruction set

type OutbOpcode = [u8; 2];

#[derive(Debug, PartialEq)]
struct Configuration {
    opcode: OutbOpcode,
    fd: RawFd,
}

impl Configuration {
    fn parse<'a>(target_name: &str, arguments: impl IntoIterator<Item = &'a str>) -> Result<Self> {
        const ARGUMENT_PORT: &str = "port";
        const ARGUMENT_FD: &str = "fd";

        ensure!(
            TARGET == target_name,
            "expected target: '{TARGET}' got: '{target_name}'"
        );

        let mut port = None;
        let mut fd = None;
        for argument in arguments {
            let (argument, value) = argument
                .split_once('=')
                .with_context(|| format!("missing '{argument}' argument value"))?;
            let value = value
                .parse::<i64>()
                .with_context(|| format!("non-integer '{argument}' argument"))?;

            match argument {
                ARGUMENT_PORT => {
                    ensure!(port.is_none(), "duplicate '{argument}' argument");

                    port =
                        Some(u8::try_from(value).with_context(|| {
                            format!("'{argument}' argument too large or negative")
                        })?);
                }
                ARGUMENT_FD => {
                    ensure!(fd.is_none(), "duplicate '{argument}' argument");

                    let value = i32::try_from(value)
                        .with_context(|| format!("'{argument}' argument too large"))?;
                    ensure!(!value.is_negative(), "'{argument}' argument is negative");
                    fd = Some(value);
                }
                argument => bail!("unknown '{argument}' argument"),
            }
        }
        let port = port.with_context(|| format!("missing '{ARGUMENT_PORT}' argument"))?;
        let fd = fd.with_context(|| format!("missing '{ARGUMENT_FD}' argument"))?;

        Ok(Self {
            opcode: [0xe6 /* OUT */, port /* imm8 */], // must match TARGET arch
            fd,
        })
    }
}

#[cfg(not(test))]
mod ffi;

#[cfg(not(test))]
mod plugin {
    use super::{Configuration, OutbOpcode, ffi};
    use anyhow::{Context, Result, ensure};
    use std::{
        ffi::{CStr, c_char, c_int, c_uint, c_void},
        os::fd::{FromRawFd, OwnedFd},
        ptr,
        sync::{Mutex, OnceLock},
    };

    struct Ready {
        id: ffi::qemu_plugin_id_t,
        opcode: OutbOpcode,
        fd: Mutex<Option<OwnedFd>>,
    }

    static READY: OnceLock<Ready> = OnceLock::new();

    #[allow(non_upper_case_globals)]
    #[unsafe(no_mangle)]
    pub static qemu_plugin_version: c_int = ffi::QEMU_PLUGIN_VERSION;

    /// Called by QEMU when the plugin is loaded.
    ///
    /// # Safety
    ///
    /// Must only be called by QEMU, which ensures that `info` is valid for the duration of the
    /// call and that `argv` points to `argc` valid, NUL-terminated strings.
    #[allow(clippy::similar_names)] // match C API
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn qemu_plugin_install(
        id: ffi::qemu_plugin_id_t,
        info: *const ffi::qemu_info_t,
        argc: c_int,
        argv: *const *const c_char,
    ) -> c_int {
        // SAFETY: forwarding the caller's guarantees
        match unsafe { install(id, info, argc, argv) } {
            Ok(()) => 0,
            Err(error) => {
                eprintln!("qemu-plugin-ready: {error:#}");
                -1
            }
        }
    }

    /// # Safety
    ///
    /// See [`qemu_plugin_install`].
    #[allow(clippy::similar_names)] // match C API
    unsafe fn install(
        id: ffi::qemu_plugin_id_t,
        info: *const ffi::qemu_info_t,
        argc: c_int,
        argv: *const *const c_char,
    ) -> Result<()> {
        // SAFETY: caller guarantees `info` is valid
        let target_name = unsafe { (*info).target_name };
        // SAFETY: caller guarantees `info`'s `target_name` is a valid, NUL-terminated string
        let target_name = unsafe { CStr::from_ptr(target_name) }
            .to_str()
            .context("non-UTF-8 target name")?;

        let argc = usize::try_from(argc).context("negative argument count")?;
        let arguments = (0..argc)
            .map(|index| {
                // SAFETY: caller guarantees `argv` points to `argc` strings
                let argument = unsafe { argv.add(index) };
                // SAFETY: caller guarantees `argv` points to `argc` valid strings
                let argument = unsafe { *argument };
                // SAFETY: caller guarantees each string is valid and NUL-terminated
                unsafe { CStr::from_ptr(argument) }
                    .to_str()
                    .context("non-UTF-8 argument")
            })
            .collect::<Result<Vec<_>>>()?;

        let configuration = Configuration::parse(target_name, arguments)?;

        let mut installed = false;
        READY.get_or_init(|| {
            installed = true;
            Ready {
                id,
                opcode: configuration.opcode,
                // SAFETY: caller is responsible for ensuring this is the correct file descriptor
                fd: Mutex::new(Some(unsafe { OwnedFd::from_raw_fd(configuration.fd) })), // must only take ownership on success
            }
        });
        ensure!(installed, "plugin already configured");

        // SAFETY: `id` is this plugin's and `on_translation_block_translate` matches the callback
        // type and ignores its `userdata`
        unsafe {
            ffi::qemu_plugin_register_vcpu_tb_trans_cb(
                id,
                Some(on_translation_block_translate),
                ptr::null_mut(),
            );
        };

        Ok(())
    }

    /// # Safety
    ///
    /// Must only be called by QEMU, which ensures that `tb` is valid for the duration of the call.
    unsafe extern "C" fn on_translation_block_translate(
        tb: *mut ffi::qemu_plugin_tb,
        _userdata: *mut c_void,
    ) {
        let ready = READY.get().expect("plugin configured");

        // SAFETY: caller guarantees `tb` is valid
        let instructions = unsafe { ffi::qemu_plugin_tb_n_insns(tb) };
        for index in 0..instructions {
            // SAFETY: caller guarantees `tb` is valid and `index` is in-bounds
            let instruction = unsafe { ffi::qemu_plugin_tb_get_insn(tb, index) };

            // SAFETY: `instruction` is valid for the duration of the caller
            if unsafe { ffi::qemu_plugin_insn_size(instruction) } != ready.opcode.len() {
                continue;
            }

            let mut data = OutbOpcode::default();
            // SAFETY: `instruction` is valid for the duration of the caller and `data` is
            // writable for `data.len()` bytes
            let length = unsafe {
                ffi::qemu_plugin_insn_data(instruction, data.as_mut_ptr().cast(), data.len())
            };
            if (length != ready.opcode.len()) || (data != ready.opcode) {
                continue;
            }

            // SAFETY: `instruction` is valid for the duration of the caller and
            // `on_instruction_execute` matches the callback type and ignores its `userdata`
            unsafe {
                ffi::qemu_plugin_register_vcpu_insn_exec_cb(
                    instruction,
                    Some(on_instruction_execute),
                    ffi::QEMU_PLUGIN_CB_NO_REGS,
                    ptr::null_mut(),
                );
            };
        }
    }

    /// # Safety
    ///
    /// Must only be called by QEMU.
    unsafe extern "C" fn on_instruction_execute(_vcpu_index: c_uint, _userdata: *mut c_void) {
        let ready = READY.get().expect("plugin configured");

        // close fd to signal parent process
        if ready.fd.lock().expect("lock fd").take().is_none() {
            return;
        }

        // SAFETY: the string is valid and NUL-terminated
        unsafe { ffi::qemu_plugin_outs(c"VM has signaled that it is ready\n".as_ptr()) };
        // SAFETY: `ready.id` is this plugin's and it is uninstalled at most once since its `fd`
        // is only taken once
        unsafe { ffi::qemu_plugin_uninstall(ready.id, None, ptr::null_mut()) };
    }
}

#[cfg(test)]
mod tests {
    use super::{Configuration, TARGET};

    #[test]
    fn configure() {
        assert_eq!(
            Configuration::parse(TARGET, ["port=255", "fd=3"]).expect("configure"),
            Configuration {
                opcode: [0xe6, 0xff],
                fd: 3,
            }
        );
    }

    #[test]
    fn configure_errors() {
        for (target_name, arguments, expected) in [
            ("aarch64", &["port=1", "fd=3"][..], "expected target"),
            (TARGET, &["port=1"], "missing 'fd' argument"),
            (TARGET, &["fd=3"], "missing 'port' argument"),
            (TARGET, &["port=1", "port=2", "fd=3"], "duplicate 'port'"),
            (TARGET, &["port=256", "fd=3"], "too large or negative"),
            (TARGET, &["port=1", "fd=-1"], "is negative"),
            (TARGET, &["port=one", "fd=3"], "non-integer 'port'"),
            (TARGET, &["port", "fd=3"], "missing 'port' argument value"),
            (TARGET, &["port=1", "fd=3", "other=0"], "unknown 'other'"),
        ] {
            let error = Configuration::parse(target_name, arguments.iter().copied())
                .expect_err("invalid configuration");
            assert!(
                error.to_string().contains(expected),
                "{arguments:?}: '{error}' does not contain '{expected}'"
            );
        }
    }
}
