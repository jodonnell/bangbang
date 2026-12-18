//! An implicit OpenXR API layer that drops `XR_SWAPCHAIN_USAGE_MUTABLE_FORMAT_BIT` from every
//! swapchain an OpenGL ES instance creates.
//!
//! Godot 4.7.2 asks for the mutable-format bit on its colour swapchain for every renderer
//! (`modules/openxr/openxr_api.cpp`, `create_main_swapchains`). Only its Vulkan renderer uses it
//! (to view an sRGB image as linear); its OpenGL renderer (Compatibility, this game's renderer
//! for now) never makes a second view of the image. On the Quest 3 the bit costs the eye buffer
//! the GPU's framebuffer compression: with it, a frame drawing nothing kept the memory bus 91% busy
//! at 2352×2464 per eye and read 6.2 GB/s; without it (a patched engine), 24% and 1.1 GB/s
//! (measured in pfp, Neon Rally: its docs/plans/MR_GPU_PLAN.md). The layer makes that change with
//! the stock engine.
//!
//! The Android OpenXR loader finds the layer through its manifest in the APK's assets
//! (`openxr/1/api_layers/implicit.d/`), and loads this library by name from the APK's native
//! libraries. The layer passes every other call straight to the next layer or the runtime, and
//! changes nothing when the instance did not enable `XR_KHR_opengl_es_enable` (a Vulkan build
//! would need the bit).
// The layer is the loader's C interface: raw structs, function pointers and C strings throughout.
#![allow(unsafe_code)]

use std::ffi::{c_char, c_void, CStr};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

/// `XrResult`.
pub type XrResult = i32;
/// `XR_SUCCESS`.
pub const XR_SUCCESS: XrResult = 0;
/// `XR_ERROR_INITIALIZATION_FAILED`.
pub const XR_ERROR_INITIALIZATION_FAILED: XrResult = -6;
/// `XR_ERROR_FUNCTION_UNSUPPORTED`.
pub const XR_ERROR_FUNCTION_UNSUPPORTED: XrResult = -7;
/// An `XrInstance` or `XrSession` handle (a pointer-sized opaque handle on 64-bit targets).
pub type XrHandle = u64;
/// `PFN_xrVoidFunction`.
pub type VoidFunction = Option<unsafe extern "C" fn()>;
/// `PFN_xrGetInstanceProcAddr`.
pub type GetInstanceProcAddr =
    Option<unsafe extern "C" fn(XrHandle, *const c_char, *mut VoidFunction) -> XrResult>;
/// `PFN_xrCreateApiLayerInstance`.
pub type CreateApiLayerInstance = Option<
    unsafe extern "C" fn(
        *const XrInstanceCreateInfo,
        *const XrApiLayerCreateInfo,
        *mut XrHandle,
    ) -> XrResult,
>;
/// `PFN_xrCreateSwapchain`.
pub type CreateSwapchain =
    Option<unsafe extern "C" fn(XrHandle, *const XrSwapchainCreateInfo, *mut XrHandle) -> XrResult>;

/// `XR_SWAPCHAIN_USAGE_MUTABLE_FORMAT_BIT`.
pub const MUTABLE_FORMAT_BIT: u64 = 0x40;
/// The extension whose instances get the bit dropped.
const OPENGL_ES_EXTENSION: &CStr = c"XR_KHR_opengl_es_enable";

/// `XrLoaderInterfaceStructs` values the layer checks.
const LOADER_INFO: i32 = 1;
const API_LAYER_REQUEST: i32 = 2;
const API_LAYER_CREATE_INFO: i32 = 4;
const API_LAYER_NEXT_INFO: i32 = 5;
/// `XR_CURRENT_LOADER_API_LAYER_VERSION`.
const LOADER_API_LAYER_VERSION: u32 = 1;

/// `XrNegotiateLoaderInfo`.
#[repr(C)]
#[derive(Debug)]
pub struct XrNegotiateLoaderInfo {
    pub struct_type: i32,
    pub struct_version: u32,
    pub struct_size: usize,
    pub min_interface_version: u32,
    pub max_interface_version: u32,
    pub min_api_version: u64,
    pub max_api_version: u64,
}

/// `XrNegotiateApiLayerRequest`.
#[repr(C)]
#[derive(Debug)]
pub struct XrNegotiateApiLayerRequest {
    pub struct_type: i32,
    pub struct_version: u32,
    pub struct_size: usize,
    pub layer_interface_version: u32,
    pub layer_api_version: u64,
    pub get_instance_proc_addr: GetInstanceProcAddr,
    pub create_api_layer_instance: CreateApiLayerInstance,
}

/// `XrApiLayerNextInfo`.
#[repr(C)]
#[derive(Debug)]
pub struct XrApiLayerNextInfo {
    pub struct_type: i32,
    pub struct_version: u32,
    pub struct_size: usize,
    pub layer_name: [c_char; 256],
    pub next_get_instance_proc_addr: GetInstanceProcAddr,
    pub next_create_api_layer_instance: CreateApiLayerInstance,
    pub next: *mut XrApiLayerNextInfo,
}

/// `XrApiLayerCreateInfo`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct XrApiLayerCreateInfo {
    pub struct_type: i32,
    pub struct_version: u32,
    pub struct_size: usize,
    pub loader_instance: *mut c_void,
    pub settings_file_location: [c_char; 512],
    pub next_info: *mut XrApiLayerNextInfo,
}

/// `XrApplicationInfo`.
#[repr(C)]
#[derive(Debug)]
pub struct XrApplicationInfo {
    pub application_name: [c_char; 128],
    pub application_version: u32,
    pub engine_name: [c_char; 128],
    pub engine_version: u32,
    pub api_version: u64,
}

/// `XrInstanceCreateInfo`.
#[repr(C)]
#[derive(Debug)]
pub struct XrInstanceCreateInfo {
    pub ty: i32,
    pub next: *const c_void,
    pub create_flags: u64,
    pub application_info: XrApplicationInfo,
    pub enabled_api_layer_count: u32,
    pub enabled_api_layer_names: *const *const c_char,
    pub enabled_extension_count: u32,
    pub enabled_extension_names: *const *const c_char,
}

/// `XrSwapchainCreateInfo`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct XrSwapchainCreateInfo {
    pub ty: i32,
    pub next: *const c_void,
    pub create_flags: u64,
    pub usage_flags: u64,
    pub format: i64,
    pub sample_count: u32,
    pub width: u32,
    pub height: u32,
    pub face_count: u32,
    pub array_size: u32,
    pub mip_count: u32,
}

/// The next layer's (or the runtime's) `xrGetInstanceProcAddr`, as an address; 0 before an
/// instance is made. One process holds one OpenXR instance at a time, and a new one replaces it.
static NEXT_GET_PROC: AtomicUsize = AtomicUsize::new(0);
/// The next `xrCreateSwapchain`, as an address; 0 until the application first asks for it.
static NEXT_CREATE_SWAPCHAIN: AtomicUsize = AtomicUsize::new(0);
/// Whether the current instance enabled OpenGL ES, so its swapchains lose the bit.
static STRIP: AtomicBool = AtomicBool::new(false);
/// Swapchains made without the bit since the library loaded, for the log and the tests.
static STRIPPED: AtomicU32 = AtomicU32::new(0);

/// How many swapchains the layer has made without the mutable-format bit.
pub fn stripped_count() -> u32 {
    STRIPPED.load(Ordering::Relaxed)
}

/// The usage flags a swapchain is made with: the bit dropped when `strip` is set.
pub const fn usage_flags(requested: u64, strip: bool) -> u64 {
    if strip {
        requested & !MUTABLE_FORMAT_BIT
    } else {
        requested
    }
}

/// The loader's entry point: agrees on the interface version and hands over the layer's two
/// entry points.
///
/// # Safety
/// The loader passes valid structs for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn xrNegotiateLoaderApiLayerInterface(
    loader_info: *const XrNegotiateLoaderInfo,
    _layer_name: *const c_char,
    request: *mut XrNegotiateApiLayerRequest,
) -> XrResult {
    let (Some(info), Some(req)) = (loader_info.as_ref(), request.as_mut()) else {
        return XR_ERROR_INITIALIZATION_FAILED;
    };
    if info.struct_type != LOADER_INFO
        || req.struct_type != API_LAYER_REQUEST
        || info.min_interface_version > LOADER_API_LAYER_VERSION
        || info.max_interface_version < LOADER_API_LAYER_VERSION
    {
        return XR_ERROR_INITIALIZATION_FAILED;
    }
    req.layer_interface_version = LOADER_API_LAYER_VERSION;
    // A pure pass-through: whatever API version the loader offers, the layer handles.
    req.layer_api_version = info.max_api_version;
    req.get_instance_proc_addr = Some(get_instance_proc_addr);
    req.create_api_layer_instance = Some(create_api_layer_instance);
    XR_SUCCESS
}

/// Whether `info` enables the OpenGL ES graphics extension.
///
/// # Safety
/// `info` is a valid `XrInstanceCreateInfo` whose extension list holds C strings.
unsafe fn enables_opengl_es(info: &XrInstanceCreateInfo) -> bool {
    if info.enabled_extension_names.is_null() {
        return false;
    }
    (0..info.enabled_extension_count as usize).any(|i| {
        let name = *info.enabled_extension_names.add(i);
        !name.is_null() && CStr::from_ptr(name) == OPENGL_ES_EXTENSION
    })
}

/// Creates the instance down the chain, remembering the next `xrGetInstanceProcAddr` and whether
/// the instance is OpenGL ES.
unsafe extern "C" fn create_api_layer_instance(
    info: *const XrInstanceCreateInfo,
    layer_info: *const XrApiLayerCreateInfo,
    instance: *mut XrHandle,
) -> XrResult {
    let Some(layer) = layer_info.as_ref() else {
        return XR_ERROR_INITIALIZATION_FAILED;
    };
    let Some(next) = layer.next_info.as_ref() else {
        return XR_ERROR_INITIALIZATION_FAILED;
    };
    if layer.struct_type != API_LAYER_CREATE_INFO || next.struct_type != API_LAYER_NEXT_INFO {
        return XR_ERROR_INITIALIZATION_FAILED;
    }
    let (Some(next_get_proc), Some(next_create)) = (
        next.next_get_instance_proc_addr,
        next.next_create_api_layer_instance,
    ) else {
        return XR_ERROR_INITIALIZATION_FAILED;
    };
    // The loader's interface: the next layer gets the same create info with its own link first.
    let mut down = *layer;
    down.next_info = next.next;
    let result = next_create(info, &down, instance);
    if result < 0 {
        return result;
    }
    NEXT_GET_PROC.store(next_get_proc as usize, Ordering::Release);
    NEXT_CREATE_SWAPCHAIN.store(0, Ordering::Release);
    let gles = info.as_ref().is_some_and(|i| enables_opengl_es(i));
    STRIP.store(gles, Ordering::Release);
    log(if gles {
        c"loaded: OpenGL ES instance, swapchains made without the mutable-format bit"
    } else {
        c"loaded: not an OpenGL ES instance, swapchains passed through unchanged"
    });
    result
}

/// The next layer's `xrGetInstanceProcAddr`, or `None` before an instance exists.
fn next_get_proc() -> GetInstanceProcAddr {
    let address = NEXT_GET_PROC.load(Ordering::Acquire);
    // SAFETY: the address was stored from a function pointer of this exact type.
    (address != 0).then(|| unsafe {
        std::mem::transmute::<
            usize,
            unsafe extern "C" fn(XrHandle, *const c_char, *mut VoidFunction) -> XrResult,
        >(address)
    })
}

/// Hands back the layer's `xrCreateSwapchain` and the next layer's everything else.
unsafe extern "C" fn get_instance_proc_addr(
    instance: XrHandle,
    name: *const c_char,
    function: *mut VoidFunction,
) -> XrResult {
    if name.is_null() || function.is_null() {
        return XR_ERROR_FUNCTION_UNSUPPORTED;
    }
    let Some(next) = next_get_proc() else {
        // Before the instance exists the loader answers the global functions itself.
        *function = None;
        return XR_ERROR_FUNCTION_UNSUPPORTED;
    };
    let result = next(instance, name, function);
    if result >= 0 && CStr::from_ptr(name) == c"xrCreateSwapchain" {
        if let Some(found) = *function {
            NEXT_CREATE_SWAPCHAIN.store(found as usize, Ordering::Release);
            let hook: unsafe extern "C" fn(
                XrHandle,
                *const XrSwapchainCreateInfo,
                *mut XrHandle,
            ) -> XrResult = create_swapchain;
            *function = Some(std::mem::transmute::<
                unsafe extern "C" fn(
                    XrHandle,
                    *const XrSwapchainCreateInfo,
                    *mut XrHandle,
                ) -> XrResult,
                unsafe extern "C" fn(),
            >(hook));
        }
    }
    result
}

/// `xrCreateSwapchain` with the mutable-format bit dropped for an OpenGL ES instance.
unsafe extern "C" fn create_swapchain(
    session: XrHandle,
    info: *const XrSwapchainCreateInfo,
    swapchain: *mut XrHandle,
) -> XrResult {
    let address = NEXT_CREATE_SWAPCHAIN.load(Ordering::Acquire);
    if address == 0 {
        return XR_ERROR_FUNCTION_UNSUPPORTED;
    }
    let next = std::mem::transmute::<
        usize,
        unsafe extern "C" fn(XrHandle, *const XrSwapchainCreateInfo, *mut XrHandle) -> XrResult,
    >(address);
    let Some(requested) = info.as_ref() else {
        return next(session, info, swapchain);
    };
    let strip = STRIP.load(Ordering::Acquire);
    if usage_flags(requested.usage_flags, strip) == requested.usage_flags {
        return next(session, info, swapchain);
    }
    let mut changed = *requested;
    changed.usage_flags = usage_flags(requested.usage_flags, strip);
    let result = next(session, &changed, swapchain);
    if result >= 0 {
        STRIPPED.fetch_add(1, Ordering::Relaxed);
        log(c"made a swapchain without the mutable-format bit");
    }
    result
}

/// Writes one line to the Android log under the tag `game_xr_layer` (nothing elsewhere).
fn log(message: &CStr) {
    #[cfg(target_os = "android")]
    {
        #[link(name = "log")]
        extern "C" {
            fn __android_log_write(priority: i32, tag: *const c_char, text: *const c_char) -> i32;
        }
        const ANDROID_LOG_INFO: i32 = 4;
        // SAFETY: both strings are NUL-terminated and live for the call.
        unsafe {
            __android_log_write(
                ANDROID_LOG_INFO,
                c"game_xr_layer".as_ptr(),
                message.as_ptr(),
            );
        }
    }
    #[cfg(not(target_os = "android"))]
    let _ = message;
}

#[cfg(test)]
mod tests;
