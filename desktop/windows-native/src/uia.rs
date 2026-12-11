//! UI Automation for Reze's custom-drawn controls, so Narrator and NVDA
//! announce and operate them as GTK's AT-SPI roles and Android's nodes.
//!
//! A control (or a drawn surface with parts, as the tab strip) is attached
//! with a function that describes it as an [`access::Model`] and one that
//! performs an [`Action`]. The window answers `WM_GETOBJECT` with a
//! provider; the provider reads the last snapshot of the model, so it is
//! safe on UI Automation's own threads, and posts actions back to the
//! window's thread. Each repaint refreshes the snapshot (while a screen
//! reader listens) and raises the events between the two models.

use crate::access::{self, Action, Change, Element, Model, Role};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ptr::null_mut;
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::core::{implement, Error, IUnknown, IUnknownImpl, Result, BOOL, BSTR, HRESULT, PCWSTR};
use windows::Win32::Foundation::{E_INVALIDARG, HWND as Hwnd, LPARAM as LParam, WPARAM as WParam};
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Variant::{VARIANT, VT_I4};
use windows::Win32::UI::Accessibility as ua;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetFocus, IsWindowEnabled};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const SUBCLASS: usize = 0xA11E;
/// The trailing refresh of a throttled surface.
const TIMER: usize = 0xA11E;

type Describe = Box<dyn Fn(HWND) -> Option<Model>>;
type Act = Box<dyn Fn(HWND, Option<u32>, Action)>;

struct Surface {
    describe: Describe,
    act: Act,
    interval: Duration,
    last: Cell<Option<Instant>>,
}

thread_local! {
    static SURFACES: RefCell<HashMap<isize, Rc<Surface>>> = RefCell::new(HashMap::new());
}

/// The models the providers read, from any thread.
fn snapshots() -> std::sync::MutexGuard<'static, HashMap<isize, Arc<Model>>> {
    static SNAPSHOTS: OnceLock<Mutex<HashMap<isize, Arc<Model>>>> = OnceLock::new();
    SNAPSHOTS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn action_message() -> u32 {
    static MESSAGE: OnceLock<u32> = OnceLock::new();
    *MESSAGE.get_or_init(|| unsafe { RegisterWindowMessageW(windows_sys::w!("Reze.Accessibility.Action")) })
}

/// Make a control accessible: `describe` fills its model from the state
/// the drawing code uses, `act` performs what a screen reader asks.
pub unsafe fn attach(
    hwnd: HWND,
    describe: impl Fn(HWND) -> Option<Model> + 'static,
    act: impl Fn(HWND, Option<u32>, Action) + 'static,
) {
    attach_throttled(hwnd, Duration::ZERO, describe, act);
}

/// As [`attach`], for a surface that repaints every frame while it
/// scrolls: its model is refreshed at most once per `interval`.
pub unsafe fn attach_throttled(
    hwnd: HWND,
    interval: Duration,
    describe: impl Fn(HWND) -> Option<Model> + 'static,
    act: impl Fn(HWND, Option<u32>, Action) + 'static,
) {
    if hwnd.is_null() {
        return;
    }
    let surface = Rc::new(Surface {
        describe: Box::new(describe),
        act: Box::new(act),
        interval,
        last: Cell::new(None),
    });
    SURFACES.with(|surfaces| surfaces.borrow_mut().insert(hwnd as isize, surface));
    SetWindowSubclass(hwnd, Some(subclass), SUBCLASS, 0);
}

/// Give a native control (an edit field, a list) the name its painted
/// label shows, through MSAA dynamic annotation, which UI Automation reads.
pub unsafe fn label(hwnd: HWND, name: &str) {
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    thread_local! {
        static SERVICES: Option<ua::IAccPropServices> = unsafe {
            CoCreateInstance(&ua::CLSID_AccPropServices, None::<&IUnknown>, CLSCTX_INPROC_SERVER).ok()
        };
    }
    if hwnd.is_null() {
        return;
    }
    let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
    SERVICES.with(|services| {
        if let Some(services) = services {
            let _ = services.SetHwndPropStr(
                Hwnd(hwnd),
                OBJID_CLIENT as u32,
                CHILDID_SELF,
                ua::PROPID_ACC_NAME,
                PCWSTR(wide.as_ptr()),
            );
        }
    });
}

/// Whether a window is one of Reze's owner-drawn buttons.
pub unsafe fn is_button(hwnd: HWND) -> bool {
    if hwnd.is_null() {
        return false;
    }
    let mut class = [0u16; 16];
    let length = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32).max(0) as usize;
    let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
    String::from_utf16_lossy(&class[..length]).eq_ignore_ascii_case("button")
        && style & BS_TYPEMASK as u32 == BS_OWNERDRAW as u32
}

/// Press an owner-drawn button as a click does: Enter, and UI Automation's
/// Invoke, Toggle and Select.
pub unsafe fn press(button: HWND) -> bool {
    if !is_button(button) || IsWindowEnabled(button) == 0 || IsWindowVisible(button) == 0 {
        return false;
    }
    let id = GetDlgCtrlID(button) as u16 as usize;
    SendMessageW(GetParent(button), WM_COMMAND, id | ((BN_CLICKED as usize) << 16), button as isize);
    true
}

/// Enter on a focused toolbar button presses it, as Space already does.
pub unsafe fn enter_presses(event: &MSG, window: HWND) -> bool {
    event.message == WM_KEYDOWN
        && event.wParam == 0x0d
        && event.lParam & (1 << 30) == 0
        && GetParent(event.hwnd) == window
        && press(event.hwnd)
}

unsafe fn surface(hwnd: HWND) -> Option<Rc<Surface>> {
    SURFACES.with(|surfaces| surfaces.borrow().get(&(hwnd as isize)).cloned())
}

unsafe extern "system" fn subclass(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    if msg == WM_GETOBJECT && l as i32 == ua::UiaRootObjectId {
        refresh(hwnd);
        if snapshots().contains_key(&(hwnd as isize)) {
            let root: ua::IRawElementProviderSimple = Node::new(hwnd, None).into();
            return ua::UiaReturnRawElementProvider(Hwnd(hwnd), WParam(w), LParam(l), &root).0;
        }
    }
    if msg == action_message() && msg != 0 && l != 0 {
        let (key, action) = *Box::from_raw(l as *mut (Option<u32>, Action));
        if let Some(surface) = surface(hwnd) {
            (surface.act)(hwnd, key, action);
        }
        return 0;
    }
    match msg {
        WM_TIMER if w == TIMER => {
            KillTimer(hwnd, TIMER);
            refresh(hwnd);
            return 0;
        }
        WM_NCDESTROY => {
            SURFACES.with(|surfaces| surfaces.borrow_mut().remove(&(hwnd as isize)));
            snapshots().remove(&(hwnd as isize));
            ua::UiaReturnRawElementProvider(Hwnd(hwnd), WParam(0), LParam(0), None::<&ua::IRawElementProviderSimple>);
            RemoveWindowSubclass(hwnd, Some(subclass), id);
        }
        _ => {}
    }
    let result = DefSubclassProc(hwnd, msg, w, l);
    if matches!(msg, WM_PAINT | WM_SETFOCUS | WM_KILLFOCUS | WM_SETTEXT | WM_ENABLE | WM_SHOWWINDOW) {
        changed(hwnd);
    }
    result
}

/// The control changed (it repainted, or focus moved): refresh its model
/// while a screen reader listens.
unsafe fn changed(hwnd: HWND) {
    if !ua::UiaClientsAreListening().as_bool() {
        return;
    }
    let Some(surface) = surface(hwnd) else {
        return;
    };
    if let Some(last) = surface.last.get() {
        if last.elapsed() < surface.interval {
            SetTimer(hwnd, TIMER, surface.interval.as_millis() as u32, None);
            return;
        }
    }
    refresh(hwnd);
}

unsafe fn refresh(hwnd: HWND) {
    let Some(surface) = surface(hwnd) else {
        return;
    };
    surface.last.set(Some(Instant::now()));
    let Some(model) = (surface.describe)(hwnd) else {
        return;
    };
    let new = Arc::new(model);
    let old = snapshots().insert(hwnd as isize, new.clone());
    let Some(old) = old else {
        return;
    };
    if *old == *new || !ua::UiaClientsAreListening().as_bool() {
        return;
    }
    for change in access::changes(&old, &new) {
        raise(hwnd, change);
    }
}

fn toggle_state(on: bool) -> ua::ToggleState {
    if on {
        ua::ToggleState_On
    } else {
        ua::ToggleState_Off
    }
}

fn expand_state(open: Option<bool>) -> ua::ExpandCollapseState {
    match open {
        Some(true) => ua::ExpandCollapseState_Expanded,
        Some(false) => ua::ExpandCollapseState_Collapsed,
        None => ua::ExpandCollapseState_LeafNode,
    }
}

unsafe fn raise(hwnd: HWND, change: Change) {
    let node = |key: Option<u32>| -> ua::IRawElementProviderSimple { Node::new(hwnd, key).into() };
    let property = |key: Option<u32>, id: ua::UIA_PROPERTY_ID, old: VARIANT, new: VARIANT| {
        let _ = ua::UiaRaiseAutomationPropertyChangedEvent(&node(key), id, &old, &new);
    };
    match change {
        Change::Children => {
            let _ = ua::UiaRaiseStructureChangedEvent(&node(None), ua::StructureChangeType_ChildrenInvalidated, null_mut(), 0);
        }
        Change::Focus(key) => {
            if GetFocus() == hwnd {
                let _ = ua::UiaRaiseAutomationEvent(&node(Some(key)), ua::UIA_AutomationFocusChangedEventId);
            }
        }
        Change::Name(key, old, new) => property(key, ua::UIA_NamePropertyId, old.as_str().into(), new.as_str().into()),
        Change::Toggled(key, old, new) => property(
            key,
            ua::UIA_ToggleToggleStatePropertyId,
            toggle_state(old).0.into(),
            toggle_state(new).0.into(),
        ),
        Change::Selected(key, on) => {
            property(key, ua::UIA_SelectionItemIsSelectedPropertyId, (!on).into(), on.into());
            if on {
                let _ = ua::UiaRaiseAutomationEvent(&node(key), ua::UIA_SelectionItem_ElementSelectedEventId);
            }
        }
        Change::Expanded(key, old, new) => property(
            key,
            ua::UIA_ExpandCollapseExpandCollapseStatePropertyId,
            expand_state(Some(old)).0.into(),
            expand_state(Some(new)).0.into(),
        ),
        Change::Range(key, old, new) => property(key, ua::UIA_RangeValueValuePropertyId, old.into(), new.into()),
        Change::Value(key, old, new) => property(key, ua::UIA_ValueValuePropertyId, old.as_str().into(), new.as_str().into()),
        Change::Enabled(key, on) => property(key, ua::UIA_IsEnabledPropertyId, (!on).into(), on.into()),
    }
}

fn not_available() -> Error {
    // UIA_E_ELEMENTNOTAVAILABLE: the control is gone.
    Error::from_hresult(HRESULT(0x8004_0201_u32 as i32))
}

fn not_enabled() -> Error {
    // UIA_E_ELEMENTNOTENABLED
    Error::from_hresult(HRESULT(0x8004_0200_u32 as i32))
}

fn invalid_operation() -> Error {
    // UIA_E_INVALIDOPERATION
    Error::from_hresult(HRESULT(0x8013_1509_u32 as i32))
}

fn control_type(role: Role) -> ua::UIA_CONTROLTYPE_ID {
    match role {
        Role::Button | Role::ToggleButton | Role::Switch | Role::MenuButton => ua::UIA_ButtonControlTypeId,
        Role::RadioButton => ua::UIA_RadioButtonControlTypeId,
        Role::Tab => ua::UIA_TabControlTypeId,
        Role::TabItem => ua::UIA_TabItemControlTypeId,
        Role::Tree => ua::UIA_TreeControlTypeId,
        Role::TreeItem => ua::UIA_TreeItemControlTypeId,
        Role::Slider => ua::UIA_SliderControlTypeId,
        Role::Text | Role::Heading(_) => ua::UIA_TextControlTypeId,
        Role::Document => ua::UIA_DocumentControlTypeId,
        Role::Group => ua::UIA_GroupControlTypeId,
        Role::Hyperlink => ua::UIA_HyperlinkControlTypeId,
        Role::CheckBox => ua::UIA_CheckBoxControlTypeId,
    }
}

/// One element's properties. The window's own host provider answers for a
/// whole control's focus, rectangle and enabled state.
fn property(element: &Element, root: bool, id: ua::UIA_PROPERTY_ID) -> VARIANT {
    let text = |value: &str| -> VARIANT {
        if value.is_empty() {
            VARIANT::default()
        } else {
            value.into()
        }
    };
    match id {
        ua::UIA_ControlTypePropertyId => control_type(element.role).0.into(),
        ua::UIA_NamePropertyId => text(&element.name),
        ua::UIA_HelpTextPropertyId => text(&element.help),
        ua::UIA_AcceleratorKeyPropertyId => text(&element.shortcut),
        ua::UIA_LocalizedControlTypePropertyId => match element.role {
            Role::Switch => crate::i18n::tr("toggle switch").into(),
            Role::MenuButton => crate::i18n::tr("menu button").into(),
            _ => VARIANT::default(),
        },
        ua::UIA_LevelPropertyId if element.level > 0 => (element.level as i32).into(),
        ua::UIA_PositionInSetPropertyId => element.position.map_or_else(VARIANT::default, |(at, _)| (at as i32).into()),
        ua::UIA_SizeOfSetPropertyId => element.position.map_or_else(VARIANT::default, |(_, of)| (of as i32).into()),
        ua::UIA_HeadingLevelPropertyId => match element.role {
            Role::Heading(level) => (ua::HeadingLevel1.0 + level.clamp(1, 9) as i32 - 1).into(),
            _ => VARIANT::default(),
        },
        ua::UIA_IsKeyboardFocusablePropertyId if !root => element.focusable.into(),
        ua::UIA_HasKeyboardFocusPropertyId if !root => element.focused.into(),
        ua::UIA_IsEnabledPropertyId if !root => element.enabled.into(),
        ua::UIA_IsOffscreenPropertyId if !root => element.rect.is_none().into(),
        ua::UIA_AutomationIdPropertyId if !root => element.key.to_string().as_str().into(),
        _ => VARIANT::default(),
    }
}

/// A provider for a control (`key` none) or one part drawn in it.
#[implement(
    ua::IRawElementProviderSimple,
    ua::IRawElementProviderFragment,
    ua::IRawElementProviderFragmentRoot,
    ua::IInvokeProvider,
    ua::IToggleProvider,
    ua::ISelectionItemProvider,
    ua::IExpandCollapseProvider,
    ua::IRangeValueProvider,
    ua::IValueProvider
)]
struct Node {
    hwnd: isize,
    key: Option<u32>,
}

impl Node {
    fn new(hwnd: HWND, key: Option<u32>) -> Self {
        Self { hwnd: hwnd as isize, key }
    }

    fn window(&self) -> HWND {
        self.hwnd as HWND
    }

    fn with<T>(&self, read: impl FnOnce(&Model, &Element) -> Result<T>) -> Result<T> {
        if unsafe { IsWindow(self.window()) } == 0 {
            return Err(not_available());
        }
        let model = snapshots().get(&self.hwnd).cloned().ok_or_else(not_available)?;
        let element = model.get(self.key).ok_or_else(not_available)?;
        read(&model, element)
    }

    fn element(&self) -> Result<Element> {
        self.with(|_, element| Ok(element.clone()))
    }

    /// Ask the window's thread to act; UI Automation expects no wait.
    fn post(&self, action: Action, needs_enabled: bool) -> Result<()> {
        let element = self.element()?;
        if needs_enabled && !element.enabled {
            return Err(not_enabled());
        }
        let request = Box::into_raw(Box::new((self.key, action)));
        if unsafe { PostMessageW(self.window(), action_message(), 0, request as isize) } == 0 {
            drop(unsafe { Box::from_raw(request) });
            return Err(not_available());
        }
        Ok(())
    }

    fn fragment(&self, key: Option<u32>) -> ua::IRawElementProviderFragment {
        Node { hwnd: self.hwnd, key }.into()
    }
}

impl ua::IRawElementProviderSimple_Impl for Node_Impl {
    fn ProviderOptions(&self) -> Result<ua::ProviderOptions> {
        Ok(ua::ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, id: ua::UIA_PATTERN_ID) -> Result<IUnknown> {
        let patterns = self.with(|_, element| Ok(element.patterns()))?;
        let found: Option<IUnknown> = match id {
            ua::UIA_InvokePatternId if patterns.invoke => Some(self.to_interface::<ua::IInvokeProvider>().into()),
            ua::UIA_TogglePatternId if patterns.toggle => Some(self.to_interface::<ua::IToggleProvider>().into()),
            ua::UIA_SelectionItemPatternId if patterns.selection_item => {
                Some(self.to_interface::<ua::ISelectionItemProvider>().into())
            }
            ua::UIA_ExpandCollapsePatternId if patterns.expand_collapse => {
                Some(self.to_interface::<ua::IExpandCollapseProvider>().into())
            }
            ua::UIA_RangeValuePatternId if patterns.range_value => {
                Some(self.to_interface::<ua::IRangeValueProvider>().into())
            }
            ua::UIA_ValuePatternId if patterns.value => Some(self.to_interface::<ua::IValueProvider>().into()),
            _ => None,
        };
        found.ok_or_else(Error::empty)
    }

    fn GetPropertyValue(&self, id: ua::UIA_PROPERTY_ID) -> Result<VARIANT> {
        let root = self.key.is_none();
        self.with(|_, element| Ok(property(element, root, id)))
    }

    fn HostRawElementProvider(&self) -> Result<ua::IRawElementProviderSimple> {
        match self.key {
            None => unsafe { ua::UiaHostProviderFromHwnd(Hwnd(self.window())) },
            Some(_) => Err(Error::empty()),
        }
    }
}

impl ua::IRawElementProviderFragment_Impl for Node_Impl {
    fn Navigate(&self, direction: ua::NavigateDirection) -> Result<ua::IRawElementProviderFragment> {
        let target = self.with(|model, _| {
            Ok(match (self.key, direction) {
                (None, ua::NavigateDirection_FirstChild) => model.items.first().map(|item| Some(item.key)),
                (None, ua::NavigateDirection_LastChild) => model.items.last().map(|item| Some(item.key)),
                (Some(_), ua::NavigateDirection_Parent) => Some(None),
                (Some(key), ua::NavigateDirection_NextSibling) => model.sibling(key, true).map(|item| Some(item.key)),
                (Some(key), ua::NavigateDirection_PreviousSibling) => {
                    model.sibling(key, false).map(|item| Some(item.key))
                }
                _ => None,
            })
        })?;
        target.map(|key| self.fragment(key)).ok_or_else(Error::empty)
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        let Some(key) = self.key else {
            return Ok(null_mut());
        };
        unsafe {
            let array = SafeArrayCreateVector(VT_I4, 0, 2);
            if array.is_null() {
                return Err(Error::from_hresult(HRESULT(0x8007_000E_u32 as i32)));
            }
            for (index, value) in [ua::UiaAppendRuntimeId as i32, key as i32].iter().enumerate() {
                let index = index as i32;
                SafeArrayPutElement(array, &index, (value as *const i32).cast())?;
            }
            Ok(array)
        }
    }

    fn BoundingRectangle(&self) -> Result<ua::UiaRect> {
        let element = self.element()?;
        let (Some(_), Some(rect)) = (self.key, element.rect) else {
            return Ok(ua::UiaRect::default());
        };
        let mut origin = POINT { x: rect.left, y: rect.top };
        unsafe { ClientToScreen(self.window(), &mut origin) };
        Ok(ua::UiaRect {
            left: origin.x as f64,
            top: origin.y as f64,
            width: (rect.right - rect.left) as f64,
            height: (rect.bottom - rect.top) as f64,
        })
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        self.post(Action::Focus, false)
    }

    fn FragmentRoot(&self) -> Result<ua::IRawElementProviderFragmentRoot> {
        Ok(Node { hwnd: self.hwnd, key: None }.into())
    }
}

impl ua::IRawElementProviderFragmentRoot_Impl for Node_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<ua::IRawElementProviderFragment> {
        let mut point = POINT { x: x as i32, y: y as i32 };
        unsafe { ScreenToClient(self.window(), &mut point) };
        let key = self.with(|model, _| Ok(model.hit(point.x, point.y).map(|item| item.key)))?;
        key.map(|key| self.fragment(Some(key))).ok_or_else(Error::empty)
    }

    fn GetFocus(&self) -> Result<ua::IRawElementProviderFragment> {
        let key = self.with(|model, _| Ok(model.focused().map(|item| item.key)))?;
        key.map(|key| self.fragment(Some(key))).ok_or_else(Error::empty)
    }
}

impl ua::IInvokeProvider_Impl for Node_Impl {
    fn Invoke(&self) -> Result<()> {
        self.post(Action::Invoke, true)
    }
}

impl ua::IToggleProvider_Impl for Node_Impl {
    fn Toggle(&self) -> Result<()> {
        self.post(Action::Toggle, true)
    }

    fn ToggleState(&self) -> Result<ua::ToggleState> {
        Ok(toggle_state(self.element()?.toggled.unwrap_or(false)))
    }
}

impl ua::ISelectionItemProvider_Impl for Node_Impl {
    fn Select(&self) -> Result<()> {
        self.post(Action::Select, true)
    }

    fn AddToSelection(&self) -> Result<()> {
        if self.element()?.selected == Some(true) {
            return Ok(());
        }
        Err(invalid_operation())
    }

    fn RemoveFromSelection(&self) -> Result<()> {
        if self.element()?.selected == Some(true) {
            return Err(invalid_operation());
        }
        Ok(())
    }

    fn IsSelected(&self) -> Result<BOOL> {
        Ok(self.element()?.selected.unwrap_or(false).into())
    }

    fn SelectionContainer(&self) -> Result<ua::IRawElementProviderSimple> {
        match self.key {
            Some(_) => Ok(Node { hwnd: self.hwnd, key: None }.into()),
            None => Err(Error::empty()),
        }
    }
}

impl ua::IExpandCollapseProvider_Impl for Node_Impl {
    fn Expand(&self) -> Result<()> {
        self.post(Action::Expand, true)
    }

    fn Collapse(&self) -> Result<()> {
        self.post(Action::Collapse, true)
    }

    fn ExpandCollapseState(&self) -> Result<ua::ExpandCollapseState> {
        Ok(expand_state(self.element()?.expanded))
    }
}

impl ua::IRangeValueProvider_Impl for Node_Impl {
    fn SetValue(&self, value: f64) -> Result<()> {
        let range = self.element()?.range.ok_or_else(invalid_operation)?;
        if !(range.min..=range.max).contains(&value) {
            return Err(Error::from_hresult(E_INVALIDARG));
        }
        self.post(Action::SetValue(value), true)
    }

    fn Value(&self) -> Result<f64> {
        Ok(self.element()?.range.unwrap_or_default().value)
    }

    fn IsReadOnly(&self) -> Result<BOOL> {
        Ok((!self.element()?.enabled).into())
    }

    fn Maximum(&self) -> Result<f64> {
        Ok(self.element()?.range.unwrap_or_default().max)
    }

    fn Minimum(&self) -> Result<f64> {
        Ok(self.element()?.range.unwrap_or_default().min)
    }

    fn LargeChange(&self) -> Result<f64> {
        Ok(self.element()?.range.unwrap_or_default().large)
    }

    fn SmallChange(&self) -> Result<f64> {
        Ok(self.element()?.range.unwrap_or_default().small)
    }
}

impl ua::IValueProvider_Impl for Node_Impl {
    fn SetValue(&self, _: &PCWSTR) -> Result<()> {
        Err(invalid_operation())
    }

    fn Value(&self) -> Result<BSTR> {
        Ok(BSTR::from(self.element()?.value.as_str()))
    }

    fn IsReadOnly(&self) -> Result<BOOL> {
        Ok(true.into())
    }
}
