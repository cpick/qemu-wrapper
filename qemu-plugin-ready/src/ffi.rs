//! Bindings to the subset of QEMU's plugin API used by this plugin.
//!
//! These must match QEMU's `include/qemu-plugin.h` for [`QEMU_PLUGIN_VERSION`].

#![allow(non_camel_case_types)]

use std::{
    ffi::{c_char, c_int, c_uint, c_void},
    marker::{PhantomData, PhantomPinned},
};

pub const QEMU_PLUGIN_VERSION: c_int = 7;

pub type qemu_plugin_id_t = u64;

/// Leading fields of `qemu_info_t`.
///
/// Only ever accessed through a pointer provided by QEMU, so the trailing fields are omitted.
#[repr(C)]
pub struct qemu_info_t {
    pub target_name: *const c_char,
}

#[repr(C)]
pub struct qemu_plugin_tb {
    _data: [u8; 0],
    _marker: PhantomData<(*mut u8, PhantomPinned)>,
}

#[repr(C)]
pub struct qemu_plugin_insn {
    _data: [u8; 0],
    _marker: PhantomData<(*mut u8, PhantomPinned)>,
}

pub type qemu_plugin_cb_flags = c_uint;
pub const QEMU_PLUGIN_CB_NO_REGS: qemu_plugin_cb_flags = 0;

pub type qemu_plugin_udata_cb_t = Option<unsafe extern "C" fn(userdata: *mut c_void)>;
pub type qemu_plugin_vcpu_udata_cb_t =
    Option<unsafe extern "C" fn(vcpu_index: c_uint, userdata: *mut c_void)>;
pub type qemu_plugin_vcpu_tb_trans_cb_t =
    Option<unsafe extern "C" fn(tb: *mut qemu_plugin_tb, userdata: *mut c_void)>;

// provided by the QEMU executable that loads the plugin (see `build.rs`)
unsafe extern "C" {
    pub fn qemu_plugin_uninstall(
        id: qemu_plugin_id_t,
        cb: qemu_plugin_udata_cb_t,
        userdata: *mut c_void,
    );

    pub fn qemu_plugin_register_vcpu_tb_trans_cb(
        id: qemu_plugin_id_t,
        cb: qemu_plugin_vcpu_tb_trans_cb_t,
        userdata: *mut c_void,
    );

    pub fn qemu_plugin_register_vcpu_insn_exec_cb(
        insn: *mut qemu_plugin_insn,
        cb: qemu_plugin_vcpu_udata_cb_t,
        flags: qemu_plugin_cb_flags,
        userdata: *mut c_void,
    );

    pub fn qemu_plugin_tb_n_insns(tb: *const qemu_plugin_tb) -> usize;

    pub fn qemu_plugin_tb_get_insn(tb: *const qemu_plugin_tb, idx: usize) -> *mut qemu_plugin_insn;

    pub fn qemu_plugin_insn_data(
        insn: *const qemu_plugin_insn,
        dest: *mut c_void,
        len: usize,
    ) -> usize;

    pub fn qemu_plugin_insn_size(insn: *const qemu_plugin_insn) -> usize;

    pub fn qemu_plugin_outs(string: *const c_char);
}
