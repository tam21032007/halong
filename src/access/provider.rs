//! The part Windows' UI Automation talks to: each window is one thing with a
//! list of buttons, switches, sliders, boxes and texts in it.
//!
//! From Smooth (GPL-3.0-only), changed since.
// The names of the constants come from Windows.
#![allow(non_upper_case_globals)]

use std::sync::OnceLock;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Variant::{VARIANT, VT_I4};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, PostMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP};
use windows::core::{BOOL, BSTR, Error, HRESULT, IUnknown, Interface, Result, implement, s, w};

use super::{Act, Node, Role, note_question, snap};
use crate::layout::RectF;

/// WM_GETOBJECT's lParam, when it is UI Automation that asks.
const ASKS: i32 = -25;
/// Set in a mouse message's wParam while the left button is down.
const LEFT_DOWN: usize = 1;

pub(super) fn is_question(lp: LPARAM) -> bool {
    lp.0 as i32 == ASKS
}

// ------------------------------------------------------------- Windows' side

type Raw = *mut core::ffi::c_void;

/// What is used of uiautomationcore.dll, which is loaded only when somebody
/// asks: most PCs never do.
struct Uia {
    give: unsafe extern "system" fn(HWND, WPARAM, LPARAM, Raw) -> LRESULT,
    host: unsafe extern "system" fn(HWND, *mut Raw) -> HRESULT,
    changed: unsafe extern "system" fn(Raw, i32, *const i32, i32) -> HRESULT,
    event: unsafe extern "system" fn(Raw, i32) -> HRESULT,
    /// Not in every Windows 10.
    say: Option<unsafe extern "system" fn(Raw, i32, i32, Raw, Raw) -> HRESULT>,
}

fn uia() -> Option<&'static Uia> {
    static DLL: OnceLock<Option<Uia>> = OnceLock::new();
    DLL.get_or_init(|| unsafe {
        let dll = LoadLibraryExW(w!("uiautomationcore.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        // SAFETY: the types are those of UIAutomationCoreApi.h.
        Some(Uia {
            give: std::mem::transmute(GetProcAddress(dll, s!("UiaReturnRawElementProvider"))?),
            host: std::mem::transmute(GetProcAddress(dll, s!("UiaHostProviderFromHwnd"))?),
            changed: std::mem::transmute(GetProcAddress(dll, s!("UiaRaiseStructureChangedEvent"))?),
            event: std::mem::transmute(GetProcAddress(dll, s!("UiaRaiseAutomationEvent"))?),
            say: GetProcAddress(dll, s!("UiaRaiseNotificationEvent")).map(|f| std::mem::transmute(f)),
        })
    })
    .as_ref()
}

fn root(win: isize) -> IRawElementProviderSimple {
    Root { win }.into()
}

pub(super) fn answer(h: HWND, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    let u = uia()?;
    let r = root(h.0 as isize);
    // SAFETY: Windows takes a reference of its own.
    Some(unsafe { (u.give)(h, wp, lp, r.as_raw()) })
}

/// Other things are in the window now.
pub(super) fn changed(win: isize) {
    if let Some(u) = uia() {
        let r = root(win);
        let _ = unsafe { (u.changed)(r.as_raw(), StructureChangeType_ChildrenInvalidated.0, std::ptr::null(), 0) };
    }
}

/// The keyboard is on this one now.
pub(super) fn focused(win: isize, id: i32) {
    if let Some(u) = uia() {
        let item: IRawElementProviderSimple = Item { win, id }.into();
        let _ = unsafe { (u.event)(item.as_raw(), UIA_AutomationFocusChangedEventId.0) };
    }
}

pub(super) fn announce(win: isize, words: &str) {
    let Some(say) = uia().and_then(|u| u.say) else { return };
    let (r, words, id) = (root(win), BSTR::from(words), BSTR::from("halong"));
    // SAFETY: a BSTR is one pointer, only read by the call.
    unsafe {
        let _ = say(r.as_raw(), NotificationKind_Other.0, NotificationProcessing_ImportantMostRecent.0, std::mem::transmute_copy(&words), std::mem::transmute_copy(&id));
    }
}

/// Windows lets go of what it was given for a window that is about to go.
pub(super) fn forget(h: HWND) {
    if let Some(u) = uia() {
        unsafe { (u.give)(h, WPARAM(0), LPARAM(0), std::ptr::null_mut()) };
    }
}

// ------------------------------------------------------------- answers

fn missing() -> Error {
    Error::from_hresult(HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32))
}

/// "There is none" is not an error, but this is how it is said.
fn nothing<T>() -> Result<T> {
    Err(Error::empty())
}

fn hwnd(win: isize) -> HWND {
    HWND(win as *mut _)
}

/// Where the window's own coordinates start on the screen.
fn origin(win: isize) -> (f64, f64) {
    let mut p = POINT::default();
    let _ = unsafe { ClientToScreen(hwnd(win), &mut p) };
    (f64::from(p.x), f64::from(p.y))
}

fn on_screen(win: isize, r: RectF) -> UiaRect {
    let (x, y) = origin(win);
    UiaRect { left: x + f64::from(r.x), top: y + f64::from(r.y), width: f64::from(r.w), height: f64::from(r.h) }
}

/// Presses the left button there and lets it go, by message: the window does
/// it when it comes to it, not within the question.
fn click(win: isize, x: f32, y: f32) {
    let at = |v: f32| (v.round() as i32 as u32 & 0xFFFF) as isize;
    let lp = LPARAM(at(y) << 16 | at(x));
    unsafe {
        let _ = PostMessageW(Some(hwnd(win)), WM_LBUTTONDOWN, WPARAM(LEFT_DOWN), lp);
        let _ = PostMessageW(Some(hwnd(win)), WM_LBUTTONUP, WPARAM(0), lp);
    }
}

fn press(win: isize, act: Act) {
    match act {
        Act::Nothing => {}
        Act::Click(x, y) => click(win, x, y),
        Act::Post(msg, wp) => unsafe {
            let _ = PostMessageW(Some(hwnd(win)), msg, WPARAM(wp), LPARAM(0));
        },
    }
}

/// Where on a slider `value` is. Mirrored windows have it the other way round.
fn along(r: RectF, value: f32, mirrored: bool) -> f32 {
    let v = value.clamp(0.0, 1.0);
    r.x + r.w * if mirrored { 1.0 - v } else { v }
}

#[implement(IRawElementProviderSimple, IRawElementProviderFragment, IRawElementProviderFragmentRoot)]
struct Root {
    win: isize,
}

impl IRawElementProviderSimple_Impl for Root_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading)
    }

    fn GetPatternProvider(&self, _: UIA_PATTERN_ID) -> Result<IUnknown> {
        nothing()
    }

    fn GetPropertyValue(&self, p: UIA_PROPERTY_ID) -> Result<VARIANT> {
        note_question(self.win);
        Ok(match p {
            UIA_NamePropertyId => VARIANT::from(snap(self.win).title.as_str()),
            UIA_ControlTypePropertyId => VARIANT::from(UIA_PaneControlTypeId.0),
            UIA_IsControlElementPropertyId | UIA_IsContentElementPropertyId => VARIANT::from(true),
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        let u = uia().ok_or_else(missing)?;
        let mut raw: Raw = std::ptr::null_mut();
        // SAFETY: on success Windows gives a reference, which is ours to let go.
        unsafe {
            (u.host)(hwnd(self.win), &mut raw).ok()?;
            if raw.is_null() { Err(missing()) } else { Ok(IRawElementProviderSimple::from_raw(raw)) }
        }
    }
}

impl IRawElementProviderFragment_Impl for Root_Impl {
    fn Navigate(&self, d: NavigateDirection) -> Result<IRawElementProviderFragment> {
        note_question(self.win);
        let s = snap(self.win);
        let to = match d {
            NavigateDirection_FirstChild => s.nodes.first(),
            NavigateDirection_LastChild => s.nodes.last(),
            _ => None,
        };
        to.map(|(id, _)| Item { win: self.win, id: *id }.into()).ok_or(Error::empty())
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        let mut r = RECT::default();
        unsafe { GetWindowRect(hwnd(self.win), &mut r)? };
        Ok(UiaRect { left: r.left.into(), top: r.top.into(), width: (r.right - r.left).into(), height: (r.bottom - r.top).into() })
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        Ok(())
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(Root { win: self.win }.into())
    }
}

impl IRawElementProviderFragmentRoot_Impl for Root_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        note_question(self.win);
        let (ox, oy) = origin(self.win);
        let (x, y) = ((x - ox) as f32, (y - oy) as f32);
        let s = snap(self.win);
        // Of two that lie there the smaller one is meant: a button on its row.
        let there = s.nodes.iter().filter(|(_, n)| n.rect.contains(x, y));
        let hit = there.min_by(|(_, a), (_, b)| (a.rect.w * a.rect.h).total_cmp(&(b.rect.w * b.rect.h)));
        hit.map(|(id, _)| Item { win: self.win, id: *id }.into()).ok_or(Error::empty())
    }

    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        note_question(self.win);
        snap(self.win).focus.map(|id| Item { win: self.win, id }.into()).ok_or(Error::empty())
    }
}

#[implement(IRawElementProviderSimple, IRawElementProviderFragment, IInvokeProvider, IToggleProvider, ISelectionItemProvider, IRangeValueProvider)]
struct Item {
    win: isize,
    id: i32,
}

impl Item {
    fn get<T>(&self, f: impl FnOnce(&Node) -> T) -> Result<T> {
        note_question(self.win);
        snap(self.win).node(self.id).map(f).ok_or_else(missing)
    }

    fn again(&self) -> Item {
        Item { win: self.win, id: self.id }
    }

    fn press(&self) -> Result<()> {
        press(self.win, self.get(|n| n.act)?);
        Ok(())
    }
}

impl IRawElementProviderSimple_Impl for Item_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading)
    }

    fn GetPatternProvider(&self, p: UIA_PATTERN_ID) -> Result<IUnknown> {
        match (p, self.get(|n| n.role)?) {
            (UIA_InvokePatternId, Role::Button | Role::Edit { .. }) => IInvokeProvider::from(self.again()).cast(),
            (UIA_TogglePatternId, Role::Switch(_)) => IToggleProvider::from(self.again()).cast(),
            (UIA_SelectionItemPatternId, Role::Choice(_)) => ISelectionItemProvider::from(self.again()).cast(),
            (UIA_RangeValuePatternId, Role::Slider(_)) => IRangeValueProvider::from(self.again()).cast(),
            _ => nothing(),
        }
    }

    fn GetPropertyValue(&self, p: UIA_PROPERTY_ID) -> Result<VARIANT> {
        self.get(|n| match p {
            UIA_NamePropertyId => VARIANT::from(n.name.as_str()),
            UIA_ControlTypePropertyId => VARIANT::from(
                match n.role {
                    Role::Button => UIA_ButtonControlTypeId,
                    Role::Switch(_) => UIA_CheckBoxControlTypeId,
                    Role::Choice(_) => UIA_RadioButtonControlTypeId,
                    Role::Slider(_) => UIA_SliderControlTypeId,
                    Role::Edit { .. } => UIA_EditControlTypeId,
                    Role::Text => UIA_TextControlTypeId,
                }
                .0,
            ),
            UIA_IsKeyboardFocusablePropertyId => VARIANT::from(n.role != Role::Text),
            UIA_HasKeyboardFocusPropertyId => VARIANT::from(snap(self.win).focus == Some(self.id)),
            UIA_IsOffscreenPropertyId => VARIANT::from(false),
            UIA_IsEnabledPropertyId | UIA_IsControlElementPropertyId | UIA_IsContentElementPropertyId => VARIANT::from(true),
            UIA_IsPasswordPropertyId => VARIANT::from(n.role == Role::Edit { password: true }),
            UIA_AutomationIdPropertyId => VARIANT::from(format!("{:x}", self.id).as_str()),
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        nothing()
    }
}

impl IRawElementProviderFragment_Impl for Item_Impl {
    fn Navigate(&self, d: NavigateDirection) -> Result<IRawElementProviderFragment> {
        note_question(self.win);
        let s = snap(self.win);
        let me = s.at(self.id).ok_or_else(missing)?;
        let to = match d {
            NavigateDirection_Parent => return Ok(Root { win: self.win }.into()),
            NavigateDirection_NextSibling => s.nodes.get(me + 1),
            NavigateDirection_PreviousSibling => me.checked_sub(1).and_then(|i| s.nodes.get(i)),
            _ => None,
        };
        to.map(|(id, _)| Item { win: self.win, id: *id }.into()).ok_or(Error::empty())
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        unsafe {
            let a = SafeArrayCreateVector(VT_I4, 0, 2);
            if a.is_null() {
                return Err(missing());
            }
            for (i, v) in [UiaAppendRuntimeId as i32, self.id].iter().enumerate() {
                SafeArrayPutElement(a, &(i as i32), std::ptr::from_ref(v).cast())?;
            }
            Ok(a)
        }
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        self.get(|n| on_screen(self.win, n.rect))
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        // Only a box can have the keyboard, and gets it by a click.
        if matches!(self.get(|n| n.role)?, Role::Edit { .. }) { self.press() } else { Ok(()) }
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(Root { win: self.win }.into())
    }
}

impl IInvokeProvider_Impl for Item_Impl {
    fn Invoke(&self) -> Result<()> {
        self.press()
    }
}

impl IToggleProvider_Impl for Item_Impl {
    fn Toggle(&self) -> Result<()> {
        self.press()
    }

    fn ToggleState(&self) -> Result<ToggleState> {
        self.get(|n| if n.role == Role::Switch(true) { ToggleState_On } else { ToggleState_Off })
    }
}

impl ISelectionItemProvider_Impl for Item_Impl {
    fn Select(&self) -> Result<()> {
        self.press()
    }

    fn AddToSelection(&self) -> Result<()> {
        self.press()
    }

    fn RemoveFromSelection(&self) -> Result<()> {
        Ok(())
    }

    fn IsSelected(&self) -> Result<BOOL> {
        self.get(|n| BOOL::from(n.role == Role::Choice(true)))
    }

    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        nothing()
    }
}

/// In per cent, as what is said beside most of them.
impl IRangeValueProvider_Impl for Item_Impl {
    fn SetValue(&self, v: f64) -> Result<()> {
        let r = self.get(|n| n.rect)?;
        click(self.win, along(r, (v / 100.0) as f32, crate::i18n::rtl()), r.y + r.h / 2.0);
        Ok(())
    }

    fn Value(&self) -> Result<f64> {
        self.get(|n| match n.role {
            Role::Slider(v) => (f64::from(v) * 100.0).round(),
            _ => 0.0,
        })
    }

    fn IsReadOnly(&self) -> Result<BOOL> {
        Ok(false.into())
    }

    fn Maximum(&self) -> Result<f64> {
        Ok(100.0)
    }

    fn Minimum(&self) -> Result<f64> {
        Ok(0.0)
    }

    fn LargeChange(&self) -> Result<f64> {
        Ok(10.0)
    }

    fn SmallChange(&self) -> Result<f64> {
        Ok(5.0)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{ASKED, publish};
    use super::*;

    fn sample(win: isize) -> IRawElementProviderFragment {
        let at = |x: f32, w: f32| RectF { x, y: 0.0, w, h: 20.0 };
        let node = |name: &str, role, rect: RectF| Node { name: name.into(), known: None, role, rect, act: Act::Click(rect.x, rect.y) };
        publish(
            hwnd(win),
            "Island",
            vec![
                node("Row", Role::Button, at(0.0, 100.0)),
                node("Remove", Role::Button, at(80.0, 20.0)),
                node("Wi-Fi", Role::Switch(true), at(200.0, 20.0)),
                node("Volume", Role::Slider(0.42), at(300.0, 100.0)),
                node("Password", Role::Edit { password: true }, at(500.0, 20.0)),
            ],
            Some(at(300.0, 100.0)),
        );
        Root { win }.into()
    }

    fn simple(f: &IRawElementProviderFragment) -> IRawElementProviderSimple {
        f.cast().unwrap()
    }

    fn name(f: &IRawElementProviderFragment) -> String {
        let v = unsafe { simple(f).GetPropertyValue(UIA_NamePropertyId) }.unwrap();
        String::from_utf16_lossy(&BSTR::try_from(&v).unwrap())
    }

    #[test]
    fn a_reader_goes_through_the_window_from_one_thing_to_the_next() {
        let root = sample(0x5150);
        assert_eq!(name(&root), "Island");
        let mut at = unsafe { root.Navigate(NavigateDirection_FirstChild) }.unwrap();
        let mut names = vec![name(&at)];
        while let Ok(next) = unsafe { at.Navigate(NavigateDirection_NextSibling) } {
            names.push(name(&next));
            at = next;
        }
        assert_eq!(names, ["Row", "Remove", "Wi-Fi", "Volume", "Password"]);
        unsafe {
            assert_eq!(name(&root.Navigate(NavigateDirection_LastChild).unwrap()), "Password");
            assert_eq!(name(&at.Navigate(NavigateDirection_Parent).unwrap()), "Island");
            assert_eq!(name(&at.Navigate(NavigateDirection_PreviousSibling).unwrap()), "Volume");
            assert!(at.Navigate(NavigateDirection_FirstChild).is_err());
        }
    }

    #[test]
    fn each_thing_does_what_it_is() {
        let root = sample(0x5151);
        let find = |want: &str| {
            let mut at = unsafe { root.Navigate(NavigateDirection_FirstChild) }.unwrap();
            while name(&at) != want {
                at = unsafe { at.Navigate(NavigateDirection_NextSibling) }.unwrap();
            }
            simple(&at)
        };
        unsafe {
            let wifi: IToggleProvider = find("Wi-Fi").GetPatternProvider(UIA_TogglePatternId).unwrap().cast().unwrap();
            assert_eq!(wifi.ToggleState().unwrap(), ToggleState_On);
            let volume: IRangeValueProvider = find("Volume").GetPatternProvider(UIA_RangeValuePatternId).unwrap().cast().unwrap();
            assert_eq!((volume.Value().unwrap(), volume.Maximum().unwrap()), (42.0, 100.0));
            assert!(find("Row").GetPatternProvider(UIA_InvokePatternId).is_ok());
            assert!(find("Row").GetPatternProvider(UIA_TogglePatternId).is_err(), "a button isn't a switch");
            // A box says that it is a password's, and nothing of what is in it.
            let secret = find("Password").GetPropertyValue(UIA_IsPasswordPropertyId).unwrap();
            assert!(bool::try_from(&secret).unwrap());
            assert!(find("Password").GetPatternProvider(UIA_ValuePatternId).is_err());
        }
    }

    #[test]
    fn the_keyboard_is_where_the_ring_is() {
        let root: IRawElementProviderFragmentRoot = sample(0x5153).cast().unwrap();
        let at = unsafe { root.GetFocus() }.unwrap();
        assert_eq!(name(&at), "Volume");
        let says = |f: &IRawElementProviderFragment| bool::try_from(&unsafe { simple(f).GetPropertyValue(UIA_HasKeyboardFocusPropertyId) }.unwrap()).unwrap();
        assert!(says(&at) && !says(&unsafe { at.Navigate(NavigateDirection_NextSibling) }.unwrap()));
    }

    #[test]
    fn what_is_gone_is_said_to_be_gone() {
        let root = sample(0x5152);
        let first = unsafe { root.Navigate(NavigateDirection_FirstChild) }.unwrap();
        // Or Windows would be told of a window that isn't there.
        ASKED.with_borrow_mut(|a| a.clear());
        publish(hwnd(0x5152), "Island", Vec::new(), None);
        assert!(unsafe { simple(&first).GetPropertyValue(UIA_NamePropertyId) }.is_err());
    }

    #[test]
    fn a_value_is_a_place_on_the_slider_in_either_direction() {
        let r = RectF { x: 100.0, y: 0.0, w: 200.0, h: 10.0 };
        assert_eq!((along(r, 0.25, false), along(r, 0.25, true), along(r, 7.0, false)), (150.0, 250.0, 300.0));
    }
}
