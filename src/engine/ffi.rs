//! Enlace mínimo a la API en C de ncnn (/usr/include/ncnn/c_api.h, ncnn 20261020).
#![allow(non_camel_case_types)]

use std::os::raw::{c_char, c_float, c_int, c_uchar, c_void};

pub type ncnn_option_t = *mut c_void;
pub type ncnn_net_t = *mut c_void;
pub type ncnn_extractor_t = *mut c_void;
pub type ncnn_mat_t = *mut c_void;

pub const NCNN_MAT_PIXEL_RGB: c_int = 1;

#[link(name = "ncnn")]
unsafe extern "C" {
    pub fn ncnn_option_create() -> ncnn_option_t;
    pub fn ncnn_option_destroy(opt: ncnn_option_t);
    pub fn ncnn_option_set_num_threads(opt: ncnn_option_t, n: c_int);
    pub fn ncnn_option_set_use_vulkan_compute(opt: ncnn_option_t, enable: c_int);

    pub fn ncnn_net_create() -> ncnn_net_t;
    pub fn ncnn_net_destroy(net: ncnn_net_t);
    pub fn ncnn_net_set_option(net: ncnn_net_t, opt: ncnn_option_t);
    pub fn ncnn_net_load_param(net: ncnn_net_t, path: *const c_char) -> c_int;
    pub fn ncnn_net_load_model(net: ncnn_net_t, path: *const c_char) -> c_int;

    pub fn ncnn_extractor_create(net: ncnn_net_t) -> ncnn_extractor_t;
    pub fn ncnn_extractor_destroy(ex: ncnn_extractor_t);
    pub fn ncnn_extractor_input(ex: ncnn_extractor_t, name: *const c_char, mat: ncnn_mat_t) -> c_int;
    pub fn ncnn_extractor_extract(ex: ncnn_extractor_t, name: *const c_char, mat: *mut ncnn_mat_t) -> c_int;

    pub fn ncnn_mat_from_pixels(pixels: *const c_uchar, type_: c_int, w: c_int, h: c_int, stride: c_int,
                                allocator: *mut c_void) -> ncnn_mat_t;
    pub fn ncnn_mat_to_pixels(mat: ncnn_mat_t, pixels: *mut c_uchar, type_: c_int, stride: c_int);
    pub fn ncnn_mat_substract_mean_normalize(mat: ncnn_mat_t, mean: *const c_float, norm: *const c_float);
    pub fn ncnn_mat_get_w(mat: ncnn_mat_t) -> c_int;
    pub fn ncnn_mat_get_h(mat: ncnn_mat_t) -> c_int;
    pub fn ncnn_mat_destroy(mat: ncnn_mat_t);
}
