//! macOS 창 단추(신호등) 배치.
//!
//! 디자인은 12pt 단추(간격 20pt)를 가정하지만 macOS 26부터는 단추가 14pt이고 간격도 더 넓습니다.
//! 그래서 단추의 실제 크기를 읽어 원하는 위치로 옮기고, 접힌 레일 폭처럼 단추에 맞춰야 하는
//! 레이아웃을 프런트엔드가 계산할 수 있도록 단추가 차지하는 영역을 돌려줍니다.
//!
//! AppKit은 창 크기를 바꾸거나 전체 화면을 나올 때 단추를 기본 위치로 되돌립니다. 창 이벤트로 고치면
//! 화면에 한 프레임 먼저 그려져 신호등이 깜빡이므로, 실행 루프가 화면을 확정(Core Animation 커밋)하기
//! 직전에 매번 위치를 확인해 어긋났을 때만 되돌립니다.

use serde::Serialize;

/// 창 왼쪽 위 기준(pt)으로 본 신호등 영역.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Lights {
    pub left: f64,
    pub right: f64,
    pub center_y: f64,
}

#[cfg(target_os = "macos")]
pub use macos::place;

#[cfg(not(target_os = "macos"))]
pub use fallback::place;

#[cfg(target_os = "macos")]
mod macos {
    use std::{cell::RefCell, collections::HashMap, ffi::c_void, ptr::null_mut, sync::{Once, OnceLock}};

    use objc2::{class, msg_send, runtime::{AnyClass, AnyObject, ClassBuilder, Sel}, sel, Encode, Encoding, MainThreadMarker};

    use super::Lights;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Point { x: f64, y: f64 }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Size { width: f64, height: f64 }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Rect { origin: Point, size: Size }

    // SAFETY: Core Graphics의 CGPoint · CGSize · CGRect와 같은 메모리 배치입니다.
    unsafe impl Encode for Point { const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]); }
    unsafe impl Encode for Size { const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]); }
    unsafe impl Encode for Rect { const ENCODING: Encoding = Encoding::Struct("CGRect", &[Point::ENCODING, Size::ENCODING]); }

    // NSWindowButton
    const CLOSE: isize = 0;
    const MINIATURIZE: isize = 1;
    const ZOOM: isize = 2;
    // NSWindowStyleMaskFullScreen
    const FULL_SCREEN: usize = 1 << 14;
    /// 이만큼(pt) 어긋나면 되돌립니다.
    const TOLERANCE: f64 = 0.25;

    type CFRunLoopObserverRef = *mut c_void;
    type CFRunLoopRef = *mut c_void;
    type CFStringRef = *const c_void;
    type CFAllocatorRef = *const c_void;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFRunLoopCommonModes: CFStringRef;
        fn CFRunLoopGetMain() -> CFRunLoopRef;
        fn CFRunLoopObserverCreate(
            allocator: CFAllocatorRef,
            activities: usize,
            repeats: u8,
            order: isize,
            callout: extern "C" fn(CFRunLoopObserverRef, usize, *mut c_void),
            context: *mut c_void,
        ) -> CFRunLoopObserverRef;
        fn CFRunLoopAddObserver(run_loop: CFRunLoopRef, observer: CFRunLoopObserverRef, mode: CFStringRef);
    }

    // kCFRunLoopBeforeWaiting. Core Animation은 같은 시점에 order 2,000,000으로 화면을 커밋합니다.
    const BEFORE_WAITING: usize = 1 << 5;
    const BEFORE_COMMIT_ORDER: isize = 1_999_999;

    thread_local! {
        /// 창(NSWindow 주소)별 요청한 배치(왼쪽 가장자리, 세로 중심). 메인 스레드에서만 접근합니다.
        static PLACEMENTS: RefCell<HashMap<usize, (f64, f64)>> = RefCell::new(HashMap::new());
    }
    static INSTALL_OBSERVER: Once = Once::new();

    unsafe fn standard_button(window: *mut AnyObject, kind: isize) -> Option<*mut AnyObject> {
        let button: *mut AnyObject = unsafe { msg_send![window, standardWindowButton: kind] };
        (!button.is_null()).then_some(button)
    }

    /// 창 좌표(원점이 왼쪽 아래)로 본 단추 사각형.
    unsafe fn rect_in_window(button: *mut AnyObject) -> Rect {
        let bounds: Rect = unsafe { msg_send![button, bounds] };
        unsafe { msg_send![button, convertRect: bounds, toView: null_mut::<AnyObject>()] }
    }

    unsafe fn buttons(window: *mut AnyObject) -> Option<[*mut AnyObject; 3]> {
        Some([
            unsafe { standard_button(window, CLOSE) }?,
            unsafe { standard_button(window, MINIATURIZE) }?,
            unsafe { standard_button(window, ZOOM) }?,
        ])
    }

    unsafe fn is_full_screen(window: *mut AnyObject) -> bool {
        let style_mask: usize = unsafe { msg_send![window, styleMask] };
        style_mask & FULL_SCREEN != 0
    }

    unsafe fn measure(window: *mut AnyObject, buttons: [*mut AnyObject; 3]) -> Lights {
        let frame: Rect = unsafe { msg_send![window, frame] };
        let rects = buttons.map(|button| unsafe { rect_in_window(button) });
        let left = rects.iter().map(|rect| rect.origin.x).fold(f64::INFINITY, f64::min);
        let right = rects.iter().map(|rect| rect.origin.x + rect.size.width).fold(f64::NEG_INFINITY, f64::max);
        let center_y = frame.size.height - (rects[0].origin.y + rects[0].size.height / 2.0);
        Lights { left, right, center_y }
    }

    /// 단추가 통째로 들어가도록 제목 표시줄 컨테이너를 키웁니다(줄이지는 않습니다).
    /// 높이가 모자라면 단추 아랫부분이 컨테이너 밖으로 나가 그 부분은 클릭이 닿지 않습니다.
    unsafe fn grow_titlebar(window: *mut AnyObject, close: *mut AnyObject, needed: f64) {
        let titlebar: *mut AnyObject = unsafe { msg_send![close, superview] };
        if titlebar.is_null() { return; }
        let container: *mut AnyObject = unsafe { msg_send![titlebar, superview] };
        let Some(container_class) = AnyClass::get(c"NSTitlebarContainerView") else { return };
        if container.is_null() || !unsafe { msg_send![container, isKindOfClass: container_class] } { return; }
        let mut frame: Rect = unsafe { msg_send![container, frame] };
        if frame.size.height >= needed { return; }
        let window_frame: Rect = unsafe { msg_send![window, frame] };
        frame.size.height = needed;
        frame.origin.y = window_frame.size.height - needed;
        let _: () = unsafe { msg_send![container, setFrame: frame] };
        let mut titlebar_frame: Rect = unsafe { msg_send![titlebar, frame] };
        titlebar_frame.size.height = needed;
        let _: () = unsafe { msg_send![titlebar, setFrame: titlebar_frame] };
    }

    unsafe fn move_buttons(window: *mut AnyObject, buttons: [*mut AnyObject; 3], left: f64, center_y: f64) -> Lights {
        let frame: Rect = unsafe { msg_send![window, frame] };
        let button_height = unsafe { rect_in_window(buttons[0]) }.size.height;
        unsafe { grow_titlebar(window, buttons[0], (center_y + button_height / 2.0).ceil() + 1.0) };
        let rects = buttons.map(|button| unsafe { rect_in_window(button) });
        // 단추 사이 간격은 시스템 값을 그대로 두고, 첫 단추의 왼쪽 가장자리와 세로 중심만 맞춥니다.
        let anchor = rects[0].origin.x;
        for (button, current) in buttons.into_iter().zip(rects) {
            let target = Rect {
                origin: Point { x: left + (current.origin.x - anchor), y: frame.size.height - center_y - current.size.height / 2.0 },
                size: current.size,
            };
            let superview: *mut AnyObject = unsafe { msg_send![button, superview] };
            if superview.is_null() { continue; }
            let in_superview: Rect = unsafe { msg_send![superview, convertRect: target, fromView: null_mut::<AnyObject>()] };
            let _: () = unsafe { msg_send![button, setFrame: in_superview] };
        }
        unsafe { measure(window, buttons) }
    }

    unsafe fn is_live_window(window: *mut AnyObject) -> bool {
        let app: *mut AnyObject = unsafe { msg_send![class!(NSApplication), sharedApplication] };
        let windows: *mut AnyObject = unsafe { msg_send![app, windows] };
        unsafe { msg_send![windows, containsObject: window] }
    }

    /// 등록한 위치에서 어긋났을 때만 단추를 다시 옮깁니다.
    unsafe fn ensure_placed(window: *mut AnyObject) {
        let Some((left, center_y)) = PLACEMENTS.with(|placements| placements.borrow().get(&(window as usize)).copied()) else { return };
        unsafe {
            if is_full_screen(window) { return; }
            let Some(buttons) = buttons(window) else { return };
            let current = measure(window, buttons);
            if (current.left - left).abs() > TOLERANCE || (current.center_y - center_y).abs() > TOLERANCE {
                move_buttons(window, buttons, left, center_y);
            }
        }
    }

    /// 실행 루프가 잠들기 직전(화면 커밋 전)에 호출됩니다. 그리기 단계를 거치지 않은 변화(포커스 · 전체 화면 해제 등)를 잡는 보조 수단입니다.
    extern "C" fn before_commit(_observer: CFRunLoopObserverRef, _activity: usize, _info: *mut c_void) {
        let windows: Vec<usize> = PLACEMENTS.with(|placements| placements.borrow().keys().copied().collect());
        for address in windows {
            let window = address as *mut AnyObject;
            // SAFETY: 메인 스레드의 실행 루프에서 불리고, 아직 열려 있는 창인지 확인한 뒤에만 건드립니다.
            unsafe { if is_live_window(window) { ensure_placed(window); } }
        }
    }

    /// 창 크기가 바뀌어 다시 그려질 때(AppKit이 단추를 되돌린 직후, 화면이 확정되기 전) 단추를 제자리로 돌려놓는 투명한 뷰입니다.
    /// 실행 루프 관찰만으로는 크기를 바꾸기 시작하는 첫 프레임에 신호등이 기본 위치로 튀었습니다.
    extern "C" fn hook_draw_rect(this: *mut AnyObject, _sel: Sel, _dirty_rect: Rect) {
        // SAFETY: AppKit이 그리기 단계에서 메인 스레드로 부릅니다.
        unsafe {
            let window: *mut AnyObject = msg_send![this, window];
            if !window.is_null() { ensure_placed(window); }
        }
    }

    /// 클릭은 아래 뷰(웹 화면)로 그대로 넘깁니다.
    extern "C" fn hook_hit_test(_this: *mut AnyObject, _sel: Sel, _point: Point) -> *mut AnyObject { null_mut() }

    fn hook_class() -> Option<&'static AnyClass> {
        static CLASS: OnceLock<usize> = OnceLock::new();
        let address = *CLASS.get_or_init(|| {
            let Some(superclass) = AnyClass::get(c"NSView") else { return 0 };
            let Some(mut builder) = ClassBuilder::new(c"HSMTrafficLightHook", superclass) else { return 0 };
            // SAFETY: 선택자와 함수 서명(그리기 · 히트 테스트)이 NSView의 메서드와 같습니다.
            unsafe {
                builder.add_method(sel!(drawRect:), hook_draw_rect as extern "C" fn(*mut AnyObject, Sel, Rect));
                builder.add_method(sel!(hitTest:), hook_hit_test as extern "C" fn(*mut AnyObject, Sel, Point) -> *mut AnyObject);
            }
            builder.register() as *const AnyClass as usize
        });
        // SAFETY: 위에서 등록한 클래스의 주소이며 프로세스가 끝날 때까지 살아 있습니다.
        (address != 0).then(|| unsafe { &*(address as *const AnyClass) })
    }

    /// 창 전체를 덮는 투명한 훅 뷰를 한 번 붙입니다.
    unsafe fn attach_hook(window: *mut AnyObject) {
        let Some(class) = hook_class() else { return };
        unsafe {
            let content: *mut AnyObject = msg_send![window, contentView];
            if content.is_null() { return; }
            let bounds: Rect = msg_send![content, bounds];
            let hook: *mut AnyObject = msg_send![class, alloc];
            let hook: *mut AnyObject = msg_send![hook, initWithFrame: bounds];
            if hook.is_null() { return; }
            let _: () = msg_send![hook, setAutoresizingMask: 18usize]; // NSViewWidthSizable | NSViewHeightSizable
            let _: () = msg_send![hook, setWantsLayer: true];
            let _: () = msg_send![hook, setLayerContentsRedrawPolicy: 2isize]; // NSViewLayerContentsRedrawDuringViewResize
            let _: () = msg_send![content, addSubview: hook];
            let _: () = msg_send![hook, release]; // addSubview가 소유합니다
        }
    }

    fn install_observer() {
        INSTALL_OBSERVER.call_once(|| {
            // SAFETY: 한 번만 만들어 메인 실행 루프에 붙이고 앱이 끝날 때까지 유지합니다.
            unsafe {
                let observer = CFRunLoopObserverCreate(std::ptr::null(), BEFORE_WAITING, 1, BEFORE_COMMIT_ORDER, before_commit, null_mut());
                if !observer.is_null() { CFRunLoopAddObserver(CFRunLoopGetMain(), observer, kCFRunLoopCommonModes); }
            }
        });
    }

    /// 신호등을 첫 단추의 왼쪽 가장자리 `left`, 세로 중심 `center_y`(둘 다 pt, 창 왼쪽 위 기준)로 옮기고 결과 영역을 돌려줍니다.
    /// 이후 AppKit이 단추를 되돌리면 화면에 나가기 전에 같은 자리로 다시 옮깁니다. 메인 스레드에서만 부를 수 있습니다.
    pub fn place(ns_window: *mut c_void, left: f64, center_y: f64) -> Result<Lights, String> {
        MainThreadMarker::new().ok_or_else(|| "창 단추는 메인 스레드에서만 옮길 수 있습니다.".to_string())?;
        let window: *mut AnyObject = ns_window.cast();
        let first_time = PLACEMENTS.with(|placements| placements.borrow_mut().insert(window as usize, (left, center_y)).is_none());
        install_observer();
        // SAFETY: Tauri가 넘겨준 살아 있는 NSWindow이며, 위에서 메인 스레드임을 확인했습니다.
        if first_time { unsafe { attach_hook(window) }; }
        // SAFETY: Tauri가 넘겨준 살아 있는 NSWindow이며, 위에서 메인 스레드임을 확인했습니다.
        unsafe {
            if is_full_screen(window) { return Err("전체 화면에서는 창 단추를 옮기지 않습니다.".to_string()); }
            let buttons = buttons(window).ok_or_else(|| "창 단추를 찾지 못했습니다.".to_string())?;
            Ok(move_buttons(window, buttons, left, center_y))
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod fallback {
    use std::ffi::c_void;

    use super::Lights;

    pub fn place(_ns_window: *mut c_void, left: f64, center_y: f64) -> Result<Lights, String> {
        Ok(Lights { left, right: left, center_y })
    }
}
