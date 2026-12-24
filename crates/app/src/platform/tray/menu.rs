//! The tray menu: what is in it, and showing it as a native popup.

use std::{
    cell::RefCell,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    System::Threading::GetCurrentThreadId,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
use winshot_resources::{tr, tr_format};

use super::{MenuState, icon};
use crate::{
    action::{Action, Request},
    platform::wide,
};

#[derive(Debug, PartialEq)]
pub enum Kind {
    Command(Request),
    Submenu(Vec<Item>),
    /// Plain text that can't be chosen.
    Label,
    Separator,
}

#[derive(Debug, PartialEq)]
pub struct Item {
    title: String,
    shortcut: String,
    symbol: &'static str,
    checked: bool,
    kind: Kind,
}

impl Item {
    fn new(title: String, symbol: &'static str, kind: Kind) -> Self {
        Self {
            title,
            shortcut: String::new(),
            symbol,
            checked: false,
            kind,
        }
    }

    fn separator() -> Self {
        Self::new(String::new(), "", Kind::Separator)
    }
}

fn symbol(action: Action) -> &'static str {
    match action {
        Action::Area => "crop",
        Action::Screen => "desktopcomputer",
        Action::Ocr => "text.viewfinder",
        Action::Quick => "square.and.arrow.down",
        Action::Last => "arrow.counterclockwise.circle",
        Action::Scroll => "scroll",
        Action::Record => "record.circle",
        Action::Gif => "photo.stack",
        Action::RecordScreen => "menubar.dock.rectangle",
        Action::History => "square.grid.2x2",
        Action::OpenImage => "photo.on.rectangle.angled",
        Action::OpenVideo => "film",
        Action::Recordings => "folder",
        Action::Clipboard => "doc.on.clipboard",
        Action::Pin => "pin.fill",
        Action::Settings => "gear",
        Action::Update => "arrow.triangle.2.circlepath",
        Action::ClearHistory | Action::Stop | Action::Quit => "",
    }
}

/// The menu in macshot's order, with the capture actions in the user's.
pub fn items(state: &MenuState) -> Vec<Item> {
    let bindings = state.prefs.bindings();
    let command = |action: Action| {
        let title = match action {
            Action::Gif => format!("{} {}", tr("Record"), tr("GIF")),
            _ => tr(action.name()),
        };
        let mut item = Item::new(
            title,
            symbol(action),
            Kind::Command(Request::Action(action)),
        );
        item.shortcut = match action {
            Action::Settings => "Ctrl+,".into(),
            Action::Quit => "Ctrl+Q".into(),
            _ => bindings
                .iter()
                .find(|(bound, _)| *bound == action)
                .and_then(|(_, chords)| chords.first())
                .map(|chord| chord.label())
                .unwrap_or_default(),
        };
        item
    };

    let mut menu: Vec<Item> = state.prefs.menu_order().into_iter().map(command).collect();
    let current = state.prefs.delay();
    let delays = [0, 3, 5, 10, 30].map(|seconds| {
        let title = match seconds {
            0 => tr("None"),
            _ => tr_format("%d seconds", &[(seconds as i32).into()]),
        };
        let mut item = Item::new(title, "", Kind::Command(Request::Delay(seconds)));
        item.checked = seconds == current;
        item
    });
    menu.push(Item::new(
        tr("Capture Delay"),
        "timer",
        Kind::Submenu(delays.into()),
    ));
    menu.push(Item::separator());
    menu.extend([Action::Record, Action::Gif, Action::RecordScreen].map(command));
    menu.push(Item::separator());
    menu.push(Item::new(
        tr("Recent Captures"),
        "clock.arrow.circlepath",
        Kind::Submenu(recent(state, command(Action::ClearHistory))),
    ));
    menu.push(command(Action::History));
    menu.push(Item::separator());
    menu.extend(
        [
            Action::OpenImage,
            Action::OpenVideo,
            Action::Recordings,
            Action::Clipboard,
            Action::Pin,
        ]
        .map(command),
    );
    menu.push(Item::separator());
    menu.extend([Action::Settings, Action::Update].map(command));
    menu.push(Item::separator());
    menu.push(command(Action::Quit));

    // macshot's own keys while the menu is open, unless the user gave them to something else.
    for (action, shortcut) in [(Action::Clipboard, "Ctrl+V"), (Action::OpenImage, "Ctrl+O")] {
        if menu.iter().any(|item| item.shortcut == shortcut) {
            continue;
        }
        let kind = Kind::Command(Request::Action(action));
        if let Some(item) = menu.iter_mut().find(|item| item.kind == kind)
            && item.shortcut.is_empty()
        {
            item.shortcut = shortcut.into();
        }
    }
    menu
}

fn recent(state: &MenuState, mut clear: Item) -> Vec<Item> {
    if state.recent.is_empty() {
        return vec![Item::new(tr("No recent captures"), "", Kind::Label)];
    }
    let mut items: Vec<Item> = state
        .recent
        .iter()
        .map(|(id, label)| Item::new(label.clone(), "", Kind::Command(Request::Edit(id.clone()))))
        .collect();
    clear.shortcut.clear();
    items.push(Item::separator());
    items.push(clear);
    items
}

/// A menu's text: `&` would underline a letter, and a tab starts the shortcut.
fn text(item: &Item) -> String {
    let mut text = item
        .title
        .replace('&', "&&")
        .replace(|c: char| c.is_control(), " ");
    if !item.shortcut.is_empty() {
        text.push('\t');
        text.push_str(&item.shortcut);
    }
    text
}

struct Popup {
    menu: HMENU,
    commands: Vec<Request>,
    /// Menus don't own their images.
    images: Vec<icon::Bitmap>,
}

impl Popup {
    fn new(items: &[Item], size: u32, color: [u8; 4]) -> Self {
        let mut popup = Self {
            menu: unsafe { CreatePopupMenu() },
            commands: vec![],
            images: vec![],
        };
        popup.fill(popup.menu, items, size, color);
        popup
    }

    fn fill(&mut self, menu: HMENU, items: &[Item], size: u32, color: [u8; 4]) {
        for item in items {
            let text = wide(text(item));
            let checked = if item.checked { MF_CHECKED } else { 0 };
            let added = unsafe {
                match &item.kind {
                    Kind::Separator => AppendMenuW(menu, MF_SEPARATOR, 0, null()),
                    Kind::Label => AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, text.as_ptr()),
                    Kind::Command(request) => {
                        self.commands.push(request.clone());
                        let id = self.commands.len();
                        AppendMenuW(menu, MF_STRING | checked, id, text.as_ptr())
                    }
                    Kind::Submenu(children) => {
                        let submenu = CreatePopupMenu();
                        self.fill(submenu, children, size, color);
                        let added = AppendMenuW(menu, MF_POPUP, submenu as usize, text.as_ptr());
                        if added == 0 {
                            DestroyMenu(submenu);
                        }
                        added
                    }
                }
            };
            if added != 0
                && !item.symbol.is_empty()
                && let Some(image) = icon::menu(item.symbol, size, color)
            {
                unsafe {
                    let mut info: MENUITEMINFOW = std::mem::zeroed();
                    info.cbSize = size_of::<MENUITEMINFOW>() as u32;
                    info.fMask = MIIM_BITMAP;
                    info.hbmpItem = image.0;
                    SetMenuItemInfoW(menu, GetMenuItemCount(menu) as u32 - 1, 1, &info);
                }
                self.images.push(image);
            }
        }
    }

    fn request(&self, command: u32) -> Option<Request> {
        self.commands
            .get((command as usize).checked_sub(1)?)
            .cloned()
    }
}

impl Drop for Popup {
    fn drop(&mut self) {
        // Submenus go with it.
        unsafe { DestroyMenu(self.menu) };
    }
}

/// The Ctrl shortcuts of an open menu, and the one that was pressed.
struct Keys {
    items: Vec<(String, Request)>,
    pressed: Option<Request>,
}

thread_local! {
    static KEYS: RefCell<Option<Keys>> = const { RefCell::new(None) };
}

/// Shows the menu above `anchor` and waits for a choice. Messages of the thread's windows are still
/// dispatched in the meantime.
pub fn show(owner: HWND, items: &[Item], anchor: POINT) -> Option<Request> {
    icon::allow_dark_menus(owner);
    let color = if icon::apps_dark() {
        [0xF2, 0xF2, 0xF2, 255]
    } else {
        [0x1A, 0x1A, 0x1A, 255]
    };
    let popup = Popup::new(items, icon::small_size(Some(anchor)), color);
    let keys = items
        .iter()
        .filter_map(|item| match &item.kind {
            Kind::Command(request) if !item.shortcut.is_empty() => {
                Some((item.shortcut.clone(), request.clone()))
            }
            _ => None,
        })
        .collect();
    KEYS.set(Some(Keys {
        items: keys,
        pressed: None,
    }));
    let command = unsafe {
        let hook = SetWindowsHookExW(
            WH_MSGFILTER,
            Some(menu_key),
            null_mut(),
            GetCurrentThreadId(),
        );
        // Otherwise a click elsewhere doesn't close the menu.
        SetForegroundWindow(owner);
        let command = TrackPopupMenuEx(
            popup.menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_LEFTALIGN | TPM_BOTTOMALIGN,
            anchor.x,
            anchor.y,
            owner,
            null(),
        );
        if !hook.is_null() {
            UnhookWindowsHookEx(hook);
        }
        PostMessageW(owner, WM_NULL, 0, 0);
        command
    };
    let pressed = KEYS.take().and_then(|keys| keys.pressed);
    popup.request(command as u32).or(pressed)
}

/// Sees only messages of the open menu, as this thread has no other window that takes keys.
unsafe extern "system" fn menu_key(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if code == MSGF_MENU as i32 {
            let message = &*(lparam as *const MSG);
            if message.message == WM_KEYDOWN && choose(message.wParam as u32) {
                EndMenu();
                return 1;
            }
        }
        CallNextHookEx(null_mut(), code, wparam, lparam)
    }
}

fn choose(key: u32) -> bool {
    let down = |key: VIRTUAL_KEY| unsafe { GetKeyState(key.into()) } < 0;
    if !down(VK_CONTROL) || [VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN].into_iter().any(down) {
        return false;
    }
    // The top bit marks a dead key.
    let letter = unsafe { MapVirtualKeyW(key, MAPVK_VK_TO_CHAR) } & 0x7FFF_FFFF;
    let Some(letter) = char::from_u32(letter).filter(|c| !c.is_control()) else {
        return false;
    };
    let shortcut = format!("Ctrl+{}", letter.to_uppercase());
    KEYS.with(|keys| {
        let Ok(mut keys) = keys.try_borrow_mut() else {
            return false;
        };
        let Some(keys) = keys.as_mut() else {
            return false;
        };
        keys.pressed = keys
            .items
            .iter()
            .find(|(item, _)| *item == shortcut)
            .map(|(_, request)| request.clone());
        keys.pressed.is_some()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{action::Chord, preferences::Prefs};
    use Request::Action as Run;

    fn state() -> MenuState {
        MenuState {
            prefs: Prefs::default(),
            recording: false,
            recent: vec![],
            suspended: false,
        }
    }

    fn find(items: &[Item], action: Action) -> &Item {
        let kind = Kind::Command(Run(action));
        items.iter().find(|item| item.kind == kind).unwrap()
    }

    #[test]
    fn original_order() {
        let items = items(&state());
        let order: Vec<Option<Action>> = items
            .iter()
            .map(|item| match item.kind {
                Kind::Command(Run(action)) => Some(action),
                _ => None,
            })
            .collect();
        use Action::*;
        assert_eq!(
            order,
            [
                Some(Area),
                Some(Screen),
                Some(Ocr),
                Some(Quick),
                Some(Last),
                Some(Scroll),
                None, // Capture Delay
                None,
                Some(Record),
                Some(Gif),
                Some(RecordScreen),
                None,
                None, // Recent Captures
                Some(History),
                None,
                Some(OpenImage),
                Some(OpenVideo),
                Some(Recordings),
                Some(Clipboard),
                Some(Pin),
                None,
                Some(Settings),
                Some(Update),
                None,
                Some(Quit),
            ]
        );
        assert!(matches!(items[6].kind, Kind::Submenu(_)));
        assert!(matches!(items[12].kind, Kind::Submenu(_)));
        for index in [7, 11, 14, 20, 23] {
            assert_eq!(items[index].kind, Kind::Separator);
        }
        for item in &items {
            assert!(item.symbol.is_empty() || winshot_resources::has_icon(item.symbol));
        }
    }

    #[test]
    fn shortcuts_and_delay_follow_the_settings() {
        let mut state = state();
        let menu = items(&state);
        assert_eq!(find(&menu, Action::Area).shortcut, "Ctrl+Shift+X");
        assert_eq!(find(&menu, Action::Screen).shortcut, "Ctrl+Shift+F");
        assert_eq!(find(&menu, Action::Scroll).shortcut, "");
        assert_eq!(find(&menu, Action::Clipboard).shortcut, "Ctrl+V");
        assert_eq!(find(&menu, Action::OpenImage).shortcut, "Ctrl+O");
        assert_eq!(find(&menu, Action::Quit).shortcut, "Ctrl+Q");

        state.prefs.set("captureDelaySeconds", 5);
        state
            .prefs
            .set("captureMenuItemOrder", ["scrollCapture", "captureArea"]);
        state.prefs.bind(Action::Scroll, &[Chord::new(b'V', 2)]);
        state.prefs.bind(Action::Clipboard, &[Chord::new(0x70, 0)]);
        state.prefs.bind(Action::Area, &[]);
        let menu = items(&state);
        assert_eq!(menu[0].kind, Kind::Command(Run(Action::Scroll)));
        assert_eq!(menu[0].shortcut, "Ctrl+V");
        assert_eq!(menu[1].shortcut, "");
        assert_eq!(find(&menu, Action::Clipboard).shortcut, "F1");
        let Kind::Submenu(delays) = &menu[6].kind else {
            panic!()
        };
        let checked: Vec<bool> = delays.iter().map(|item| item.checked).collect();
        assert_eq!(checked, [false, false, true, false, false]);
        assert_eq!(delays[4].kind, Kind::Command(Request::Delay(30)));
    }

    #[test]
    fn recent_captures() {
        let mut state = state();
        let children = |state: &MenuState| match items(state).swap_remove(12).kind {
            Kind::Submenu(children) => children,
            _ => panic!(),
        };
        let empty = children(&state);
        assert_eq!((empty.len(), &empty[0].kind), (1, &Kind::Label));

        state.recent = vec![("id-1".into(), "1 × 2\tR&D\n".into())];
        let filled = children(&state);
        assert_eq!(filled[0].kind, Kind::Command(Request::Edit("id-1".into())));
        assert_eq!(text(&filled[0]), "1 × 2 R&&D ");
        assert_eq!(filled[1].kind, Kind::Separator);
        assert_eq!(filled[2].kind, Kind::Command(Run(Action::ClearHistory)));
    }

    #[test]
    fn native_menu_commands() {
        let mut state = state();
        state.recent = vec![("one".into(), "1".into()), ("two".into(), "2".into())];
        let popup = Popup::new(&items(&state), 20, [255; 4]);
        unsafe {
            assert_eq!(GetMenuItemCount(popup.menu), 25);
            let recent = GetSubMenu(popup.menu, 12);
            assert_eq!(GetMenuItemCount(recent), 4);
            let request = |menu, index| popup.request(GetMenuItemID(menu, index));
            assert_eq!(request(popup.menu, 0), Some(Run(Action::Area)));
            assert_eq!(request(popup.menu, 24), Some(Run(Action::Quit)));
            assert_eq!(request(recent, 1), Some(Request::Edit("two".into())));
            assert_eq!(request(recent, 3), Some(Run(Action::ClearHistory)));
            let delay = GetSubMenu(popup.menu, 6);
            assert_eq!(request(delay, 1), Some(Request::Delay(3)));
        }
        assert_eq!(popup.request(0), None);
        assert_eq!(popup.request(1000), None);
        assert!(popup.images.len() >= 18);
    }
}
