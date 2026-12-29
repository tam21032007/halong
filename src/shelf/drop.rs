//! What is dragged onto the open island: files, for the shelf or to be
//! converted, and text, for the clipboard's list.

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

use windows::Win32::Foundation::{HWND, POINT, POINTL, S_OK};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL};
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{
    CF_UNICODETEXT, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl, RegisterDragDrop, ReleaseStgMedium,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{CLSID_DragDropHelper, IDropTargetHelper};
use windows::core::{HSTRING, Ref, Result, implement};

use super::News;
use crate::clipboard::dragout;
use crate::clipboard::store::{MAX_TEXT_BYTES, accept_text};
use crate::clipboard::watch::{PRIVATE_FORMATS, capture_decision};
use crate::events::{AppEvent, EventSender};
use crate::log;
use crate::taskbar::drop::dropped_files;
use crate::tools;
use crate::tools::convert::kind_of;

/// Which of the two tabs that take files there are, and the one that takes text.
static SHELF: AtomicBool = AtomicBool::new(false);
static TOOLS: AtomicBool = AtomicBool::new(false);
static CLIPS: AtomicBool = AtomicBool::new(false);

pub fn set_tabs(shelf: bool, tools: bool, clips: bool) {
    SHELF.store(shelf, Ordering::Relaxed);
    TOOLS.store(tools, Ordering::Relaxed);
    CLIPS.store(clips, Ordering::Relaxed);
}

fn in_memory(format: u16) -> FORMATETC {
    FORMATETC { cfFormat: format, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 }
}

fn named(format: &str) -> u16 {
    unsafe { RegisterClipboardFormatW(&HSTRING::from(format)) as u16 }
}

/// Reads one format of a drag with `f`; `None` when it doesn't bring that.
fn read<R>(data: &IDataObject, format: u16, f: impl FnOnce(&[u8]) -> R) -> Option<R> {
    unsafe {
        let mut m = data.GetData(&in_memory(format)).ok()?;
        let g = m.u.hGlobal;
        let p = GlobalLock(g) as *const u8;
        let out = (!p.is_null()).then(|| {
            // SAFETY: the block is locked, and as large as it says.
            let r = f(std::slice::from_raw_parts(p, GlobalSize(g)));
            let _ = GlobalUnlock(g);
            r
        });
        ReleaseStgMedium(&mut m);
        out
    }
}

/// Whether a drag brings text that may be kept: not when its program marks it
/// as nothing for a history, the same way as a copy.
fn has_text(data: &IDataObject) -> bool {
    // S_FALSE says that there is none.
    let has = |format: u16| unsafe { data.QueryGetData(&in_memory(format)) } == S_OK;
    let marks: Vec<String> = PRIVATE_FORMATS.iter().filter(|name| has(named(name))).map(|name| name.to_string()).collect();
    let can = named("CanIncludeInClipboardHistory");
    let can = has(can).then(|| read(data, can, |b| b.first_chunk().map(|x| u32::from_le_bytes(*x)))).flatten().flatten();
    has(CF_UNICODETEXT.0) && capture_decision(false, &marks, can, false).is_some()
}

/// The text of a drag, unless it is empty or longer than what is kept.
fn dropped_text(data: &IDataObject) -> Option<String> {
    let text = read(data, CF_UNICODETEXT.0, |b| {
        // Each unit is a byte or more as we keep it: one over is too long already.
        let units = b.chunks_exact(2).take(MAX_TEXT_BYTES + 1).map(|u| u16::from_le_bytes([u[0], u[1]]));
        String::from_utf16_lossy(&units.take_while(|u| *u != 0).collect::<Vec<_>>())
    });
    text.filter(|t| accept_text(t))
}

struct Helper(IDropTargetHelper);

// SAFETY: OLE calls a drop target only on the thread that registered it, which
// is the one that has made the helper.
unsafe impl Send for Helper {}
unsafe impl Sync for Helper {}

#[implement(IDropTarget)]
struct Target {
    tx: EventSender,
    /// What is dragged can be used, and converted.
    good: AtomicBool,
    convert: AtomicBool,
    /// It is a text, for the clipboard's list.
    text: AtomicBool,
    x: AtomicI32,
    y: AtomicI32,
    hwnd: isize,
    /// Draws what is dragged over the island too, as over other windows.
    helper: Option<Helper>,
}

/// The files stay where they are: never a move.
fn taken(allowed: DROPEFFECT) -> DROPEFFECT {
    if allowed.0 & DROPEFFECT_COPY.0 != 0 { DROPEFFECT_COPY } else { DROPEFFECT(allowed.0 & DROPEFFECT_LINK.0) }
}

impl Target_Impl {
    /// Tells the helper about each step, with what a drop would do.
    fn help(&self, effect: *mut DROPEFFECT, pt: &POINTL, step: impl FnOnce(&IDropTargetHelper, &POINT, DROPEFFECT) -> Result<()>) {
        // SAFETY: as in `set`.
        let does = unsafe { effect.as_ref() }.copied().unwrap_or(DROPEFFECT_NONE);
        if let Some(Helper(h)) = &self.helper {
            // Without it only the pointer is seen.
            let _ = step(h, &POINT { x: pt.x, y: pt.y }, does);
        }
    }

    fn set(&self, effect: *mut DROPEFFECT) {
        // SAFETY: OLE passes a valid effect for the call (checked anyway).
        if let Some(e) = unsafe { effect.as_mut() } {
            *e = if self.good.load(Ordering::Relaxed) { taken(*e) } else { DROPEFFECT_NONE };
        }
    }

    /// Says where it is, when it has moved (OLE asks all the time).
    fn over(&self, pt: &POINTL, first: bool) {
        let x = self.x.swap(pt.x, Ordering::Relaxed);
        let y = self.y.swap(pt.y, Ordering::Relaxed);
        let moved = first || (x, y) != (pt.x, pt.y);
        if moved && self.good.load(Ordering::Relaxed) && SHELF.load(Ordering::Relaxed) && !self.text.load(Ordering::Relaxed) {
            self.tx.send(AppEvent::Shelf(News::Over { x: pt.x, y: pt.y, convert: self.convert.load(Ordering::Relaxed) }));
        }
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, data: Ref<IDataObject>, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        // Our own drags (a clipboard card, a file of the shelf) start over the island.
        let files = if dragout::running() { Vec::new() } else { data.as_ref().map(dropped_files).unwrap_or_default() };
        let convert = TOOLS.load(Ordering::Relaxed) && files.iter().any(|f| kind_of(f).is_some());
        let shelf = SHELF.load(Ordering::Relaxed);
        let text = files.is_empty() && !dragout::running() && CLIPS.load(Ordering::Relaxed) && data.as_ref().is_some_and(has_text);
        self.convert.store(convert, Ordering::Relaxed);
        self.text.store(text, Ordering::Relaxed);
        self.good.store(convert || text || (shelf && !files.is_empty()), Ordering::Relaxed);
        if convert && !shelf {
            self.tx.send(AppEvent::Tool(tools::News::DragIn));
        }
        if text {
            self.tx.send(AppEvent::ClipOver);
        }
        self.over(pt, true);
        self.set(effect);
        let hwnd = HWND(self.hwnd as *mut _);
        self.help(effect, pt, |h, at, does| unsafe { h.DragEnter(hwnd, data.as_ref(), at, does) });
        Ok(())
    }

    fn DragOver(&self, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        self.over(pt, false);
        self.set(effect);
        self.help(effect, pt, |h, at, does| unsafe { h.DragOver(at, does) });
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        if let Some(Helper(h)) = &self.helper {
            let _ = unsafe { h.DragLeave() };
        }
        self.tx.send(AppEvent::Shelf(News::Left));
        Ok(())
    }

    fn Drop(&self, data: Ref<IDataObject>, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        self.set(effect);
        self.help(effect, pt, |h, at, does| unsafe { h.Drop(data.as_ref(), at, does) });
        if !self.good.load(Ordering::Relaxed) {
            return Ok(());
        }
        if self.text.load(Ordering::Relaxed) {
            if let Some(text) = data.as_ref().and_then(dropped_text) {
                self.tx.send(AppEvent::ClipAdd { text, code_from: None });
            }
            return Ok(());
        }
        let files = data.as_ref().map(dropped_files).unwrap_or_default();
        self.tx.send(if SHELF.load(Ordering::Relaxed) {
            AppEvent::Shelf(News::Dropped { files, x: pt.x, y: pt.y, convert: self.convert.load(Ordering::Relaxed) })
        } else {
            AppEvent::Tool(tools::News::Files(files))
        });
        Ok(())
    }
}

/// Lets the island take files and text.
pub fn accept(hwnd: HWND, tx: EventSender) {
    let no = || AtomicBool::new(false);
    let helper = unsafe { CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER) }.ok().map(Helper);
    let target: IDropTarget = Target { tx, good: no(), convert: no(), text: no(), x: AtomicI32::new(0), y: AtomicI32::new(0), hwnd: hwnd.0 as isize, helper }.into();
    if let Err(e) = unsafe { RegisterDragDrop(hwnd, &target) } {
        log::debug(&format!("island: no drops: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Ole::DROPEFFECT_MOVE;

    /// What another program would drag: `text`, and the formats called `marks`,
    /// with a 0 in each.
    fn dragged(text: &str, marks: &[&str]) -> IDataObject {
        use windows::Win32::Foundation::HGLOBAL;
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, STGMEDIUM, STGMEDIUM_0};
        use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc};
        use windows::Win32::UI::Shell::SHCreateDataObject;
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let obj: IDataObject = SHCreateDataObject(None, None, None).unwrap();
            let put = |format: u16, units: &[u16]| {
                let g: HGLOBAL = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2).unwrap();
                std::ptr::copy_nonoverlapping(units.as_ptr(), GlobalLock(g) as *mut u16, units.len());
                let _ = GlobalUnlock(g);
                let m = STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: g }, pUnkForRelease: std::mem::ManuallyDrop::new(None) };
                obj.SetData(&in_memory(format), &m, true).unwrap();
            };
            put(CF_UNICODETEXT.0, &text.encode_utf16().chain([0]).collect::<Vec<_>>());
            for name in marks {
                put(RegisterClipboardFormatW(&HSTRING::from(*name)) as u16, &[0, 0]);
            }
            obj
        }
    }

    #[test]
    fn text_is_taken_as_it_is_unless_its_program_wants_it_in_no_history() {
        let d = dragged("Hẹn gặp lúc 9 giờ\r\n", &["Rich Text Format"]);
        assert!(has_text(&d));
        assert_eq!(dropped_text(&d).as_deref(), Some("Hẹn gặp lúc 9 giờ\r\n"));
        assert_eq!(dropped_text(&dragged("  ", &[])), None, "nothing in it");
        for mark in PRIVATE_FORMATS.into_iter().chain(["CanIncludeInClipboardHistory"]) {
            assert!(!has_text(&dragged("hunter2", &[mark])), "{mark}");
        }
    }

    #[test]
    fn a_dropped_file_is_never_moved() {
        assert_eq!(taken(DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK), DROPEFFECT_COPY);
        assert_eq!(taken(DROPEFFECT_MOVE | DROPEFFECT_LINK), DROPEFFECT_LINK);
        assert_eq!(taken(DROPEFFECT_MOVE), DROPEFFECT_NONE);
    }
}
