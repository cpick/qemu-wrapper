use std::{env, fs, io::ErrorKind, path::PathBuf, process};

use nix::sys::{
    signal::{self, Signal},
    wait::WaitStatus,
};
use qemu_wrapper::QemuWrapper;

const READY_FOR_EXIT_SIGNAL_PORT: u8 = include!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/test-guest/config/ready-for-exit-signal-port"
));

const EXIT_PORT: u8 = include!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/test-guest/config/exit-port"
));

const EXIT_CODE: u8 = include!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/test-guest/config/exit-code"
));

/// Boot sector that exits without ever signaling that it's ready
fn boot_sector() -> [u8; 512] {
    const CODE: [u8; 6] = [
        0xb0,
        EXIT_CODE >> 1, // mov al, imm8 (QEMU exits with `(al << 1) | 1`)
        0xe6,
        EXIT_PORT, // out imm8, al
        0xeb,
        0xfe, // jmp to self
    ];

    let mut sector = [0; 512];
    sector[..CODE.len()].copy_from_slice(&CODE);
    sector[510..].copy_from_slice(&[0x55, 0xaa]); // boot signature
    sector
}

#[test]
fn exit_before_ready() {
    let image = scopeguard::guard(
        PathBuf::from_iter([
            env!("CARGO_TARGET_TMPDIR"),
            &format!("exit-before-ready-{}.img", process::id()),
        ]),
        |image| match fs::remove_file(image) {
            Err(error) if error.kind() == ErrorKind::NotFound => (), // removed by failed child
            result => result.expect("remove image"),
        },
    );
    fs::write(&*image, boot_sector()).expect("write image");

    // request powerdown, which must remain deferred since guest is never ready
    let qemu_wrapper = QemuWrapper::new().expect("qemu wrapper new");
    signal::raise(Signal::SIGINT).expect("signal raise");

    let status = qemu_wrapper
        .run([
            &env::args().next().expect("env args next"), // arbitrary
            "--ready-for-exit-signal-port",
            &format!("{READY_FOR_EXIT_SIGNAL_PORT:#04x}"),
            "--exit-port",
            &format!("{EXIT_PORT:#04x}"),
            "--exit-code",
            &EXIT_CODE.to_string(),
            "x86_64",
            "-drive",
            &format!(
                "format=raw,file={}",
                image.to_str().expect("image path to str")
            ),
            "-nic",
            "none",
            "-nographic",
            "-no-reboot",
        ])
        .expect("run status");
    assert!(
        matches!(status, WaitStatus::Exited(_process_id, 0)),
        "unexpected status: {status:?}"
    );
}
