//! Drives the layer through the loader's interface against a fake runtime below it.
use super::*;
use std::sync::atomic::{AtomicI32, AtomicU64};
use std::sync::Mutex;

/// The flags the fake runtime's `xrCreateSwapchain` last received.
static RUNTIME_SAW: AtomicU64 = AtomicU64::new(u64::MAX);
/// What the fake runtime's `xrCreateInstance` and `xrCreateSwapchain` return.
static INSTANCE_RESULT: AtomicI32 = AtomicI32::new(XR_SUCCESS);
static SWAPCHAIN_RESULT: AtomicI32 = AtomicI32::new(XR_SUCCESS);
/// A runtime error code (`XR_ERROR_RUNTIME_FAILURE`).
const RUNTIME_FAILURE: XrResult = -2;
/// The tests share the layer's statics, so they run one at a time.
static SERIAL: Mutex<()> = Mutex::new(());

const COLOR_ATTACHMENT: u64 = 0x1;
const SAMPLED: u64 = 0x20;
const GODOT_COLOR_USAGE: u64 = SAMPLED | COLOR_ATTACHMENT | MUTABLE_FORMAT_BIT;

unsafe extern "C" fn runtime_create_swapchain(
    _session: XrHandle,
    info: *const XrSwapchainCreateInfo,
    swapchain: *mut XrHandle,
) -> XrResult {
    RUNTIME_SAW.store((*info).usage_flags, Ordering::SeqCst);
    *swapchain = 7;
    SWAPCHAIN_RESULT.load(Ordering::SeqCst)
}

unsafe extern "C" fn runtime_noop() {}

unsafe extern "C" fn runtime_get_proc(
    _instance: XrHandle,
    name: *const c_char,
    function: *mut VoidFunction,
) -> XrResult {
    let name = CStr::from_ptr(name);
    *function = if name == c"xrCreateSwapchain" {
        let f: unsafe extern "C" fn(
            XrHandle,
            *const XrSwapchainCreateInfo,
            *mut XrHandle,
        ) -> XrResult = runtime_create_swapchain;
        Some(std::mem::transmute::<
            unsafe extern "C" fn(XrHandle, *const XrSwapchainCreateInfo, *mut XrHandle) -> XrResult,
            unsafe extern "C" fn(),
        >(f))
    } else {
        Some(runtime_noop)
    };
    XR_SUCCESS
}

unsafe extern "C" fn runtime_create_instance(
    _info: *const XrInstanceCreateInfo,
    layer_info: *const XrApiLayerCreateInfo,
    instance: *mut XrHandle,
) -> XrResult {
    // The layer must hand the runtime the chain past its own link.
    assert!(
        (*layer_info).next_info.is_null(),
        "the layer passed its own link down"
    );
    let result = INSTANCE_RESULT.load(Ordering::SeqCst);
    if result == XR_SUCCESS {
        *instance = 42;
    }
    result
}

/// Negotiates, creates an instance with `extensions` enabled and returns the layer's
/// `xrGetInstanceProcAddr`.
fn layer_instance(extensions: &[&CStr]) -> GetInstanceProcAddr {
    let (created, get_proc) = try_layer_instance(extensions);
    assert_eq!(created, XR_SUCCESS, "instance creation");
    get_proc
}

/// Negotiates and tries to create an instance with `extensions` enabled; returns the creation's
/// result and the layer's `xrGetInstanceProcAddr`.
fn try_layer_instance(extensions: &[&CStr]) -> (XrResult, GetInstanceProcAddr) {
    let loader = XrNegotiateLoaderInfo {
        struct_type: LOADER_INFO,
        struct_version: 1,
        struct_size: size_of::<XrNegotiateLoaderInfo>(),
        min_interface_version: 1,
        max_interface_version: 1,
        min_api_version: 1 << 48,
        max_api_version: (1 << 48) | (1 << 32),
    };
    let mut request = XrNegotiateApiLayerRequest {
        struct_type: API_LAYER_REQUEST,
        struct_version: 1,
        struct_size: size_of::<XrNegotiateApiLayerRequest>(),
        layer_interface_version: 0,
        layer_api_version: 0,
        get_instance_proc_addr: None,
        create_api_layer_instance: None,
    };
    // SAFETY: valid structs for the call.
    let negotiated =
        unsafe { xrNegotiateLoaderApiLayerInterface(&loader, c"test".as_ptr(), &mut request) };
    assert_eq!(negotiated, XR_SUCCESS, "negotiation");
    assert_eq!(request.layer_interface_version, 1, "interface version");
    let mut next = XrApiLayerNextInfo {
        struct_type: API_LAYER_NEXT_INFO,
        struct_version: 1,
        struct_size: size_of::<XrApiLayerNextInfo>(),
        layer_name: [0; 256],
        next_get_instance_proc_addr: Some(runtime_get_proc),
        next_create_api_layer_instance: Some(runtime_create_instance),
        next: std::ptr::null_mut(),
    };
    let layer = XrApiLayerCreateInfo {
        struct_type: API_LAYER_CREATE_INFO,
        struct_version: 1,
        struct_size: size_of::<XrApiLayerCreateInfo>(),
        loader_instance: std::ptr::null_mut(),
        settings_file_location: [0; 512],
        next_info: &mut next,
    };
    let names: Vec<*const c_char> = extensions.iter().map(|e| e.as_ptr()).collect();
    let info = XrInstanceCreateInfo {
        ty: 3,
        next: std::ptr::null(),
        create_flags: 0,
        application_info: XrApplicationInfo {
            application_name: [0; 128],
            application_version: 0,
            engine_name: [0; 128],
            engine_version: 0,
            api_version: 1 << 48,
        },
        enabled_api_layer_count: 0,
        enabled_api_layer_names: std::ptr::null(),
        enabled_extension_count: u32::try_from(names.len()).unwrap_or(0),
        enabled_extension_names: names.as_ptr(),
    };
    let mut instance: XrHandle = 0;
    let create = request
        .create_api_layer_instance
        .unwrap_or_else(|| panic!("no create entry"));
    // SAFETY: valid structs for the call.
    let created = unsafe { create(&info, &layer, &mut instance) };
    if created == XR_SUCCESS {
        assert_eq!(instance, 42, "the runtime's instance");
    }
    (created, request.get_instance_proc_addr)
}

/// Makes a swapchain with Godot's colour usage through the layer; returns what the runtime saw.
fn swapchain_usage(get_proc: GetInstanceProcAddr) -> u64 {
    let (made, saw) = make_swapchain(get_proc, GODOT_COLOR_USAGE);
    assert_eq!(made, XR_SUCCESS, "swapchain creation");
    saw
}

/// Makes a swapchain asking for `usage` through the layer; returns the result and what the
/// runtime saw.
fn make_swapchain(get_proc: GetInstanceProcAddr, usage: u64) -> (XrResult, u64) {
    let get_proc = get_proc.unwrap_or_else(|| panic!("no proc entry"));
    let mut function: VoidFunction = None;
    // SAFETY: valid name and out pointer.
    let found = unsafe { get_proc(42, c"xrCreateSwapchain".as_ptr(), &mut function) };
    assert_eq!(found, XR_SUCCESS, "xrCreateSwapchain lookup");
    let function = function.unwrap_or_else(|| panic!("no xrCreateSwapchain"));
    // SAFETY: the layer returned its xrCreateSwapchain under this name.
    let create: unsafe extern "C" fn(
        XrHandle,
        *const XrSwapchainCreateInfo,
        *mut XrHandle,
    ) -> XrResult = unsafe { std::mem::transmute(function) };
    let info = XrSwapchainCreateInfo {
        ty: 9,
        next: std::ptr::null(),
        create_flags: 0,
        usage_flags: usage,
        format: 0x8C43,
        sample_count: 1,
        width: 2352,
        height: 2464,
        face_count: 1,
        array_size: 2,
        mip_count: 1,
    };
    let mut swapchain: XrHandle = 0;
    RUNTIME_SAW.store(u64::MAX, Ordering::SeqCst);
    // SAFETY: valid structs for the call.
    let made = unsafe { create(9, &info, &mut swapchain) };
    assert_eq!(swapchain, 7, "the runtime's swapchain");
    (made, RUNTIME_SAW.load(Ordering::SeqCst))
}

/// Takes the test lock and puts the fake runtime back to succeeding.
fn serial() -> std::sync::MutexGuard<'static, ()> {
    let guard = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    INSTANCE_RESULT.store(XR_SUCCESS, Ordering::SeqCst);
    SWAPCHAIN_RESULT.store(XR_SUCCESS, Ordering::SeqCst);
    guard
}

#[test]
fn a_usage_without_the_mutable_bit_reaches_the_runtime_unchanged() {
    let _serial = serial();
    let before = stripped_count();
    let get_proc = layer_instance(&[c"XR_KHR_opengl_es_enable"]);
    let (made, saw) = make_swapchain(get_proc, SAMPLED | COLOR_ATTACHMENT);
    assert_eq!(made, XR_SUCCESS, "swapchain creation");
    assert_eq!(
        saw,
        SAMPLED | COLOR_ATTACHMENT,
        "the layer changed a usage without the bit"
    );
    assert_eq!(
        stripped_count(),
        before,
        "an unchanged usage counted as stripped"
    );
}

#[test]
fn a_failed_swapchain_is_not_counted_as_stripped() {
    let _serial = serial();
    let get_proc = layer_instance(&[c"XR_KHR_opengl_es_enable"]);
    let before = stripped_count();
    SWAPCHAIN_RESULT.store(RUNTIME_FAILURE, Ordering::SeqCst);
    let (made, saw) = make_swapchain(get_proc, GODOT_COLOR_USAGE);
    assert_eq!(made, RUNTIME_FAILURE, "the runtime's failure passed back");
    assert_eq!(saw, SAMPLED | COLOR_ATTACHMENT, "the runtime got the bit");
    assert_eq!(
        stripped_count(),
        before,
        "a failed swapchain counted as stripped"
    );
}

#[test]
fn a_failed_instance_keeps_the_layers_state() {
    let _serial = serial();
    // A Vulkan instance: its swapchains pass through.
    let get_proc = layer_instance(&[c"XR_KHR_vulkan_enable2"]);
    let next_before = NEXT_GET_PROC.load(Ordering::SeqCst);
    // A failed OpenGL ES instance must not switch stripping on, or store anything.
    INSTANCE_RESULT.store(RUNTIME_FAILURE, Ordering::SeqCst);
    let (created, _) = try_layer_instance(&[c"XR_KHR_opengl_es_enable"]);
    assert_eq!(
        created, RUNTIME_FAILURE,
        "the runtime's failure passed back"
    );
    assert_eq!(
        NEXT_GET_PROC.load(Ordering::SeqCst),
        next_before,
        "the next layer was stored"
    );
    assert!(
        !STRIP.load(Ordering::SeqCst),
        "a failed instance switched stripping on"
    );
    INSTANCE_RESULT.store(XR_SUCCESS, Ordering::SeqCst);
    assert_eq!(
        swapchain_usage(get_proc),
        GODOT_COLOR_USAGE,
        "the Vulkan usage changed"
    );
}

#[test]
fn an_opengl_es_instance_makes_swapchains_without_the_mutable_bit() {
    let _serial = serial();
    let before = stripped_count();
    let get_proc = layer_instance(&[
        c"XR_KHR_android_create_instance",
        c"XR_KHR_opengl_es_enable",
    ]);
    assert_eq!(
        swapchain_usage(get_proc),
        SAMPLED | COLOR_ATTACHMENT,
        "the runtime got the bit"
    );
    assert_eq!(
        stripped_count(),
        before + 1,
        "the count of stripped swapchains"
    );
}

#[test]
fn another_instance_passes_the_usage_through() {
    let _serial = serial();
    let before = stripped_count();
    let get_proc = layer_instance(&[c"XR_KHR_vulkan_enable2"]);
    assert_eq!(
        swapchain_usage(get_proc),
        GODOT_COLOR_USAGE,
        "the Vulkan usage changed"
    );
    assert_eq!(
        stripped_count(),
        before,
        "a pass-through counted as stripped"
    );
}

#[test]
fn usage_flags_drop_only_the_mutable_bit() {
    assert_eq!(
        usage_flags(u64::MAX, true),
        !MUTABLE_FORMAT_BIT,
        "other bits dropped"
    );
    assert_eq!(
        usage_flags(u64::MAX, false),
        u64::MAX,
        "bits dropped without strip"
    );
}
