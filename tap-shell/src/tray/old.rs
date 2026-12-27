//! Tray icons of apps that only know the tray of X11.
//!
//! Such an app has a small window for its icon, and hands that to whichever program is the
//! tray. This one keeps the window where nobody sees it, takes pictures of it, and clicks on it
//! for the user. What the app does then, such as opening a menu, is up to the app.
//!
//! The windows are in a frame with an empty shape. X11 treats them as visible, so apps paint
//! them, but there is nothing of the frame that could show on the screen.

use std::{
    collections::BTreeMap,
    error::Error,
    time::{Duration, Instant},
};

use rustix::{
    event::{poll, PollFd, PollFlags, Timespec},
    io::Errno,
};
use x11rb::{
    connection::{Connection, RequestConnection},
    errors::{ConnectionError, ReplyError, ReplyOrIdError},
    properties::{WmClass, WmSizeHints},
    protocol::{
        composite::{self, ConnectionExt as _},
        damage::{self, ConnectionExt as _},
        res::{self, ConnectionExt as _},
        shape::{self, ConnectionExt as _},
        xproto::{
            AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ClipOrdering, ColormapAlloc,
            ConfigureNotifyEvent, ConfigureWindowAux, ConnectionExt as _, CreateWindowAux,
            EventMask, ImageFormat, ImageOrder, PropMode, Rectangle, SetMode, StackMode, Window,
            WindowClass, BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT, CONFIGURE_NOTIFY_EVENT,
            MOTION_NOTIFY_EVENT,
        },
        xtest::ConnectionExt as _,
        Event,
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
    CURRENT_TIME, NONE,
};

use super::{Entry, Icon, Item, Owner, Picture, Turn, Update};
use crate::{
    bus::{self, Inbox, Outbox},
    config::Color,
};

/// The size that apps should paint their icons in.
const SIZE: u16 = 64;
/// Icons are not pictured more often than this, however often they change.
const CALM: Duration = Duration::from_millis(100);
/// More icons than this are not from apps that mean well.
const MOST: usize = 64;
/// Titles are cut, in units of four bytes.
const LONGEST: u32 = 64;
/// What the protocols call their messages and flags.
const REQUEST_DOCK: u32 = 0;
const EMBEDDED_NOTIFY: u32 = 0;
const IS_MAPPED: u32 = 1;

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        MANAGER,
        UTF8_STRING,
        _NET_SYSTEM_TRAY_COLORS,
        _NET_SYSTEM_TRAY_ICON_SIZE,
        _NET_SYSTEM_TRAY_OPCODE,
        _NET_SYSTEM_TRAY_ORIENTATION,
        _NET_SYSTEM_TRAY_VISUAL,
        _NET_WM_NAME,
        _XEMBED,
        _XEMBED_INFO,
    }
}

/// How to click on an icon. The numbers are those of the entries in the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Click {
    Single = 1,
    Double,
    Right,
}

impl Click {
    const ALL: [(Self, &str); 3] = [
        (Self::Single, "Click the tray icon"),
        (Self::Double, "Double-click the tray icon"),
        (Self::Right, "Right-click the tray icon"),
    ];

    fn numbered(id: i32) -> Option<Self> {
        let mut all = Self::ALL.into_iter().map(|(click, _)| click);
        all.find(|click| *click as i32 == id)
    }

    fn press(self) -> Press {
        let (button, times) = match self {
            Self::Single => (1, 1),
            Self::Double => (1, 2),
            Self::Right => (3, 1),
        };
        Press { button, times }
    }
}

/// A button of the mouse by its number in X11, where each step of the wheel is one as well.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Press {
    button: u8,
    times: u32,
}

impl From<Turn> for Press {
    fn from(turn: Turn) -> Self {
        let button = match (turn.is_sideways, turn.steps > 0) {
            (false, false) => 4,
            (false, true) => 5,
            (true, false) => 6,
            (true, true) => 7,
        };
        let times = turn.steps.unsigned_abs();
        Self { button, times }
    }
}

/// Nobody can look into the menu of such an app, so this has the ways to click instead.
fn menu() -> Vec<Entry> {
    let entry = |(click, label): (Click, &str)| Entry {
        id: click as i32,
        label: label.into(),
        enabled: true,
        ..Entry::default()
    };
    Click::ALL.into_iter().map(entry).collect()
}

fn key(window: Window) -> String {
    format!("x11:{window}")
}

/// The window of an icon, if it is one of these.
pub(super) fn window(key: &str) -> Option<Window> {
    key.strip_prefix("x11:")?.parse().ok()
}

enum Command {
    Press(Window, Press),
    OpenMenu(Window),
    End,
}

/// The tray for one X server. It ends when this is dropped.
pub(super) struct OldTray {
    commands: Outbox<Command>,
    pub updates: Inbox<Update>,
}

impl OldTray {
    /// `display` is what apps find in `DISPLAY`. `text` is for icons that are only a shape.
    pub fn start(display: String, text: Color) -> Result<Self, Box<dyn Error>> {
        let (commands, received) = bus::channel()?;
        let (outbox, updates) = bus::channel()?;
        std::thread::Builder::new()
            .name("old tray icons".into())
            .spawn(move || {
                if let Err(err) = run((&display, text), &received, &outbox) {
                    eprintln!("tap-shell: there are no tray icons of X11 apps: {err}");
                }
                outbox.send(Update::Items(Vec::new()));
            })?;
        Ok(Self { commands, updates })
    }

    fn press(&self, window: Window, press: Press) {
        self.commands.send(Command::Press(window, press));
    }

    pub fn click(&self, window: Window) {
        self.press(window, Click::Single.press());
    }

    /// Click with the middle button.
    pub fn click_other(&self, window: Window) {
        let (button, times) = (2, 1);
        self.press(window, Press { button, times });
    }

    pub fn scroll(&self, window: Window, turn: Turn) {
        self.press(window, turn.into());
    }

    pub fn open_menu(&self, window: Window) {
        self.commands.send(Command::OpenMenu(window));
    }

    /// Do what an entry of the menu says.
    pub fn choose(&self, window: Window, entry: i32) {
        if let Some(click) = Click::numbered(entry) {
            self.press(window, click.press());
        }
    }
}

impl Drop for OldTray {
    fn drop(&mut self) {
        self.commands.send(Command::End);
    }
}

fn run(
    (display, text): (&str, Color),
    commands: &Inbox<Command>,
    outbox: &Outbox<Update>,
) -> Result<(), Box<dyn Error>> {
    let (connection, screen) = x11rb::connect(Some(display))?;
    let mut host = Host::new(&connection, screen, text)?;
    host.claim()?;
    let mut published = Vec::new();
    loop {
        while let Some(event) = connection.poll_for_event()? {
            host.happened(&event)?;
        }
        for command in commands.updates() {
            match command {
                Command::Press(window, press) => host.press(window, press)?,
                Command::OpenMenu(window) => {
                    let menu = host.icons.contains_key(&window).then(menu);
                    outbox.send(Update::Menu(key(window), menu));
                }
                Command::End => return Ok(()),
            }
        }
        let now = Instant::now();
        host.take_pictures(now)?;
        let items = host.items();
        if items != published {
            published.clone_from(&items);
            outbox.send(Update::Items(items));
        }
        connection.flush()?;
        // Answers can have come with events, which nothing would wake this up for.
        if let Some(event) = connection.poll_for_event()? {
            host.happened(&event)?;
            continue;
        }
        let timeout = host.next_picture().map(|time| {
            let left = time.saturating_duration_since(now) + Duration::from_millis(1);
            Timespec {
                tv_sec: left.as_secs() as i64,
                tv_nsec: i64::from(left.subsec_nanos()),
            }
        });
        let mut waiting = [
            PollFd::new(connection.stream(), PollFlags::IN),
            PollFd::new(commands, PollFlags::IN),
        ];
        match poll(&mut waiting, timeout.as_ref()) {
            Ok(_) | Err(Errno::INTR) => {}
            Err(err) => return Err(err.into()),
        }
    }
}

/// Windows can go away at any time, and requests about them fail then. Only a lost connection
/// is a problem.
fn if_there<T>(reply: Result<T, ReplyError>) -> Result<Option<T>, ConnectionError> {
    match reply {
        Ok(reply) => Ok(Some(reply)),
        Err(ReplyError::X11Error(_)) => Ok(None),
        Err(ReplyError::ConnectionError(err)) => Err(err),
    }
}

/// An icon, by its window.
struct Docked {
    frame: Window,
    damage: damage::Damage,
    /// It wants to be seen.
    is_shown: bool,
    /// When to take a new picture of it.
    due: Option<Instant>,
    item: Item,
}

struct Host<'a> {
    connection: &'a RustConnection,
    root: Window,
    size: (u16, u16),
    atoms: Atoms,
    selection: u32,
    /// Says that this is the tray.
    own: Window,
    icons: BTreeMap<Window, Docked>,
}

impl<'a> Host<'a> {
    fn new(
        connection: &'a RustConnection,
        screen: usize,
        text: Color,
    ) -> Result<Self, Box<dyn Error>> {
        // Each extension wants to be asked for its version first.
        connection.composite_query_version(0, 4)?.reply()?;
        connection.damage_query_version(1, 1)?.reply()?;
        connection.shape_query_version()?.reply()?;
        connection.xtest_get_version(2, 2)?.reply()?;
        if connection
            .extension_information(res::X11_EXTENSION_NAME)?
            .is_some()
        {
            connection.res_query_version(1, 2)?.reply()?;
        }
        let atoms = Atoms::new(connection)?.reply()?;
        let name = format!("_NET_SYSTEM_TRAY_S{screen}");
        let selection = connection
            .intern_atom(false, name.as_bytes())?
            .reply()?
            .atom;
        let screen = &connection.setup().roots[screen];
        let own = connection.generate_id()?;
        let nothing = CreateWindowAux::new();
        let kind = WindowClass::INPUT_ONLY;
        connection.create_window(0, own, screen.root, -1, -1, 1, 1, 0, kind, 0, &nothing)?;
        let tell = |name: u32, kind: AtomEnum, values: &[u32]| {
            let told = connection.change_property32(PropMode::REPLACE, own, name, kind, values);
            told.map(drop)
        };
        // Icons can have holes on such a screen.
        let mut clear = screen
            .allowed_depths
            .iter()
            .filter(|depth| depth.depth == 32);
        if let Some(visual) = clear.find_map(|depth| depth.visuals.first()) {
            let name = atoms._NET_SYSTEM_TRAY_VISUAL;
            tell(name, AtomEnum::VISUALID, &[visual.visual_id])?;
        }
        tell(atoms._NET_SYSTEM_TRAY_ORIENTATION, AtomEnum::CARDINAL, &[0])?;
        let size = [SIZE.into()];
        tell(atoms._NET_SYSTEM_TRAY_ICON_SIZE, AtomEnum::CARDINAL, &size)?;
        // Plain shapes get the color of text, from 0 to 65535. The other three are for errors,
        // warnings and success.
        let text = text.map(|part| u32::from(part) * 257);
        tell(
            atoms._NET_SYSTEM_TRAY_COLORS,
            AtomEnum::CARDINAL,
            &[text; 4].concat(),
        )?;
        Ok(Self {
            connection,
            root: screen.root,
            size: (screen.width_in_pixels, screen.height_in_pixels),
            atoms,
            selection,
            own,
            icons: BTreeMap::new(),
        })
    }

    /// Become the tray, unless there is one. Then this waits until that is gone.
    fn claim(&self) -> Result<(), ReplyError> {
        let connection = self.connection;
        loop {
            let owner = connection
                .get_selection_owner(self.selection)?
                .reply()?
                .owner;
            if owner == NONE {
                break;
            }
            let watch = ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY);
            let watched = connection.change_window_attributes(owner, &watch)?.check();
            if if_there(watched)?.is_some() {
                return Ok(());
            }
        }
        // Menus of its apps come as children of this one.
        let watch = ChangeWindowAttributesAux::new().event_mask(EventMask::SUBSTRUCTURE_NOTIFY);
        connection.change_window_attributes(self.root, &watch)?;
        connection.set_selection_owner(self.own, self.selection, CURRENT_TIME)?;
        let news = [CURRENT_TIME, self.selection, self.own, 0, 0];
        let news = ClientMessageEvent::new(32, self.root, self.atoms.MANAGER, news);
        connection.send_event(false, self.root, EventMask::STRUCTURE_NOTIFY, news)?;
        Ok(())
    }

    fn happened(&mut self, event: &Event) -> Result<(), ReplyOrIdError> {
        match event {
            Event::ClientMessage(message)
                if message.type_ == self.atoms._NET_SYSTEM_TRAY_OPCODE && message.format == 32 =>
            {
                let [_, what, window, ..] = message.data.as_data32();
                if what == REQUEST_DOCK {
                    self.dock(window)?;
                }
            }
            Event::DamageNotify(change) => {
                let Some(icon) = self.icons.get_mut(&change.drawable) else {
                    return Ok(());
                };
                self.connection.damage_subtract(icon.damage, NONE, NONE)?;
                icon.due.get_or_insert_with(|| Instant::now() + CALM);
            }
            Event::PropertyNotify(change) if self.icons.contains_key(&change.window) => {
                if change.atom == self.atoms._XEMBED_INFO {
                    self.show(change.window)?;
                } else {
                    self.name(change.window)?;
                }
            }
            Event::MapRequest(wish) => {
                self.connection.map_window(wish.window)?;
            }
            // It does not get another size, and is told so.
            Event::ConfigureRequest(wish) => {
                let told = ConfigureNotifyEvent {
                    response_type: CONFIGURE_NOTIFY_EVENT,
                    sequence: 0,
                    event: wish.window,
                    window: wish.window,
                    above_sibling: NONE,
                    x: 0,
                    y: 0,
                    width: SIZE,
                    height: SIZE,
                    border_width: 0,
                    override_redirect: false,
                };
                let mask = EventMask::STRUCTURE_NOTIFY;
                self.connection.send_event(false, wish.window, mask, told)?;
            }
            // The app can take its window back.
            Event::ReparentNotify(change) => {
                let icon = self.icons.get(&change.window);
                if icon.is_some_and(|icon| icon.frame != change.parent) {
                    self.remove(change.window)?;
                }
            }
            Event::CreateNotify(new) if new.override_redirect => {
                self.keep_size(new.window, (new.width, new.height))?;
            }
            Event::ConfigureNotify(change) if change.override_redirect => {
                self.keep_size(change.window, (change.width, change.height))?;
            }
            // The root tells about all windows, others only about themselves.
            Event::DestroyNotify(gone) if gone.event == gone.window => {
                if self.icons.contains_key(&gone.window) {
                    self.remove(gone.window)?;
                } else {
                    // That was the other tray.
                    self.claim()?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Menus and the like say to X11 that nobody should arrange them, but not to Wayland. If no
    /// other X11 window is in use, xwayland-satellite makes ordinary windows of them, which would
    /// fill the screen. A fixed size is what it passes on, and tapwm lets such windows float.
    fn keep_size(&self, window: Window, (width, height): (u16, u16)) -> Result<(), ReplyError> {
        let size = Some((width.into(), height.into()));
        let hints = WmSizeHints {
            min_size: size,
            max_size: size,
            ..WmSizeHints::new()
        };
        hints.set_normal_hints(self.connection, window)?;
        Ok(())
    }

    fn dock(&mut self, window: Window) -> Result<(), ReplyOrIdError> {
        let connection = self.connection;
        if self.icons.contains_key(&window) || self.icons.len() >= MOST {
            return Ok(());
        }
        let about = connection.get_window_attributes(window)?;
        let geometry = connection.get_geometry(window)?;
        let (Some(about), Some(geometry)) = (if_there(about.reply())?, if_there(geometry.reply())?)
        else {
            return Ok(());
        };
        // Some icons get their background from the frame, which takes one of the same kind.
        let colormap = connection.generate_id()?;
        connection.create_colormap(ColormapAlloc::NONE, colormap, self.root, about.visual)?;
        let frame = connection.generate_id()?;
        let look = CreateWindowAux::new()
            .override_redirect(1)
            .border_pixel(0)
            .background_pixel(0)
            .colormap(colormap)
            // The app has to ask for another size, or to be mapped.
            .event_mask(EventMask::SUBSTRUCTURE_REDIRECT);
        let kind = WindowClass::INPUT_OUTPUT;
        let (depth, visual) = (geometry.depth, about.visual);
        connection.create_window(
            depth, frame, self.root, 0, 0, SIZE, SIZE, 0, kind, visual, &look,
        )?;
        connection.free_colormap(colormap)?;
        self.set_shape(frame, &[])?;

        let watch = EventMask::STRUCTURE_NOTIFY | EventMask::PROPERTY_CHANGE;
        let watch = ChangeWindowAttributesAux::new().event_mask(watch);
        connection.change_window_attributes(window, &watch)?;
        // The app gets its window back if this program ends.
        connection.change_save_set(SetMode::INSERT, window)?;
        connection.reparent_window(window, frame, 0, 0)?;
        let size = ConfigureWindowAux::new()
            .width(u32::from(SIZE))
            .height(u32::from(SIZE));
        connection.configure_window(window, &size)?;
        // Only then there is a picture of all of it.
        connection.composite_redirect_window(window, composite::Redirect::MANUAL)?;
        let damage = connection.generate_id()?;
        connection.damage_create(damage, window, damage::ReportLevel::NON_EMPTY)?;
        let hello = [CURRENT_TIME, EMBEDDED_NOTIFY, 0, frame, 0];
        let hello = ClientMessageEvent::new(32, window, self.atoms._XEMBED, hello);
        connection.send_event(false, window, EventMask::NO_EVENT, hello)?;
        connection.map_window(frame)?;

        let item = Item {
            key: key(window),
            has_menu: true,
            owner: self.owner(window)?,
            ..Item::default()
        };
        self.icons.insert(
            window,
            Docked {
                frame,
                damage,
                is_shown: false,
                due: None,
                item,
            },
        );
        self.name(window)?;
        self.show(window)
    }

    fn remove(&mut self, window: Window) -> Result<(), ConnectionError> {
        if let Some(icon) = self.icons.remove(&window) {
            self.connection.damage_destroy(icon.damage)?;
            self.connection.destroy_window(icon.frame)?;
        }
        Ok(())
    }

    fn set_shape(&self, frame: Window, parts: &[Rectangle]) -> Result<(), ConnectionError> {
        let (set, kind) = (shape::SO::SET, shape::SK::BOUNDING);
        let order = ClipOrdering::UNSORTED;
        self.connection
            .shape_rectangles(set, kind, order, frame, 0, 0, parts)?;
        Ok(())
    }

    /// Map the window, or not, as the app wants.
    fn show(&mut self, window: Window) -> Result<(), ReplyOrIdError> {
        let name = self.atoms._XEMBED_INFO;
        let about = self
            .connection
            .get_property(false, window, name, name, 0, 2)?;
        let about = if_there(about.reply())?;
        let flags = about.and_then(|about| about.value32()?.nth(1));
        let Some(icon) = self.icons.get_mut(&window) else {
            return Ok(());
        };
        // Many do not say, and want to be seen.
        icon.is_shown = flags.is_none_or(|flags| flags & IS_MAPPED != 0);
        if icon.is_shown {
            self.connection.map_window(window)?;
            icon.due.get_or_insert_with(|| Instant::now() + CALM);
        } else {
            self.connection.unmap_window(window)?;
            icon.due = None;
        }
        Ok(())
    }

    fn name(&mut self, window: Window) -> Result<(), ReplyOrIdError> {
        let text = |name: u32, kind: u32| {
            let text = self
                .connection
                .get_property(false, window, name, kind, 0, LONGEST)?;
            let text = if_there(text.reply())?.map(|text| text.value);
            Ok::<_, ConnectionError>(String::from_utf8_lossy(&text.unwrap_or_default()).into())
        };
        let new = text(self.atoms._NET_WM_NAME, self.atoms.UTF8_STRING)?;
        let old = text(AtomEnum::WM_NAME.into(), AtomEnum::ANY.into())?;
        if let Some(Docked { item, .. }) = self.icons.get_mut(&window) {
            let names: [String; 3] = [new, old, item.owner.id.clone()];
            let is_there = |name: &String| !name.trim().is_empty();
            item.title = names.into_iter().find(is_there).unwrap_or_default();
        }
        Ok(())
    }

    fn owner(&self, window: Window) -> Result<Owner, ConnectionError> {
        let class = WmClass::get(self.connection, window)?.reply_unchecked()?;
        let id = class.map(|class| String::from_utf8_lossy(class.class()).into_owned());
        let process = self.process(window)?;
        Ok(Owner {
            id: id.unwrap_or_default(),
            ..process.map(Owner::of).unwrap_or_default()
        })
    }

    /// The process that an icon is from, as the X server says.
    fn process(&self, window: Window) -> Result<Option<u32>, ConnectionError> {
        let server = self.connection;
        if server
            .extension_information(res::X11_EXTENSION_NAME)?
            .is_none()
        {
            return Ok(None);
        }
        let which = res::ClientIdSpec {
            client: window,
            mask: res::ClientIdMask::LOCAL_CLIENT_PID,
        };
        let reply = if_there(server.res_query_client_ids(&[which])?.reply())?;
        let ids = reply.map(|reply| reply.ids).unwrap_or_default();
        Ok(ids.iter().find_map(|id| id.value.first().copied()))
    }

    /// Those that want to be seen and have something to show.
    fn items(&self) -> Vec<Item> {
        let shown = self.icons.values().filter(|icon| icon.is_shown);
        let painted = shown.filter(|icon| icon.item.icon.picture.is_some());
        painted.map(|icon| icon.item.clone()).collect()
    }

    fn next_picture(&self) -> Option<Instant> {
        self.icons.values().filter_map(|icon| icon.due).min()
    }

    fn take_pictures(&mut self, now: Instant) -> Result<(), ReplyOrIdError> {
        let is_due = |icon: &Docked| icon.due.is_some_and(|due| now >= due);
        let due = self.icons.iter().filter(|(_, icon)| is_due(icon));
        let due: Vec<_> = due.map(|(window, _)| *window).collect();
        for window in due {
            let picture = self.picture(window)?;
            if let Some(icon) = self.icons.get_mut(&window) {
                icon.due = None;
                // While an app paints, there can be nothing for a moment.
                if picture.is_some() {
                    icon.item.icon = Icon {
                        picture,
                        ..Icon::default()
                    };
                }
            }
        }
        Ok(())
    }

    fn picture(&self, window: Window) -> Result<Option<Picture>, ReplyOrIdError> {
        let connection = self.connection;
        // Each size of a window has a picture of its own, so get the one that counts now.
        let pixmap = connection.generate_id()?;
        let named = connection.composite_name_window_pixmap(window, pixmap)?;
        if if_there(named.check())?.is_none() {
            return Ok(None);
        }
        let (all, zero) = (u32::MAX, 0);
        let Some(size) = if_there(connection.get_geometry(pixmap)?.reply())? else {
            return Ok(None);
        };
        let (width, height) = (size.width.min(512), size.height.min(512));
        let image =
            connection.get_image(ImageFormat::Z_PIXMAP, pixmap, zero, 0, width, height, all)?;
        let image = if_there(image.reply())?;
        connection.free_pixmap(pixmap)?;
        let is_reversed = connection.setup().image_byte_order == ImageOrder::MSB_FIRST;
        Ok(image.and_then(|image| {
            let size = (usize::from(width), usize::from(height));
            to_picture(size, image.depth, is_reversed, &image.data)
        }))
    }

    /// Press a button on an icon as with a real mouse. Many apps ignore anything else.
    fn press(&self, window: Window, press: Press) -> Result<(), ReplyOrIdError> {
        let Some(icon) = self.icons.get(&window) else {
            return Ok(());
        };
        let connection = self.connection;
        let (width, height) = self.size;
        let side = i32::from(SIZE);
        // Apps open their menus here, above the bar.
        let x = (i32::from(width) - side) / 2;
        let y = i32::from(height) - side;
        let place = ConfigureWindowAux::new()
            .x(x)
            .y(y)
            .width(u32::from(SIZE))
            .height(u32::from(SIZE))
            .stack_mode(StackMode::ABOVE);
        connection.configure_window(icon.frame, &place)?;
        // The mouse only finds what has a shape. Without a background, that paints nothing, so
        // there is still nothing to see.
        let bare = ChangeWindowAttributesAux::new().background_pixmap(NONE);
        connection.change_window_attributes(icon.frame, &bare)?;
        let whole = Rectangle {
            x: 0,
            y: 0,
            width: SIZE,
            height: SIZE,
        };
        self.set_shape(icon.frame, &[whole])?;
        let fake = |what: u8, detail: u8| {
            let (x, y) = ((x + side / 2) as i16, (y + side / 2) as i16);
            connection.xtest_fake_input(what, detail, CURRENT_TIME, self.root, x, y, 0)
        };
        fake(MOTION_NOTIFY_EVENT, 0)?;
        for _ in 0..press.times {
            fake(BUTTON_PRESS_EVENT, press.button)?;
            fake(BUTTON_RELEASE_EVENT, press.button)?;
        }
        // The server has to be done with that before the shape goes away again.
        connection.sync()?;
        self.set_shape(icon.frame, &[])?;
        let black = ChangeWindowAttributesAux::new().background_pixel(0);
        connection.change_window_attributes(icon.frame, &black)?;
        Ok(())
    }
}

/// `None` if there is nothing to see. What is around the icon and has only one color is cut off,
/// as many apps do not paint in the size that they get.
fn to_picture(
    (width, height): (usize, usize),
    depth: u8,
    is_reversed: bool,
    data: &[u8],
) -> Option<Picture> {
    if data.len() != width * height * 4 || ![24, 32].contains(&depth) {
        return None;
    }
    let mut pixels: Vec<[u8; 4]> = data
        .chunks_exact(4)
        .map(|pixel| {
            let mut pixel = [pixel[0], pixel[1], pixel[2], pixel[3]];
            if is_reversed {
                pixel.reverse();
            }
            let [b, g, r, a] = pixel;
            let alpha = if depth == 32 { a } else { u8::MAX };
            // They are multiplied by the alpha.
            let whole = |part: u8| {
                let part = u32::from(part) * 255 / u32::from(alpha.max(1));
                part.min(255) as u8
            };
            [whole(r), whole(g), whole(b), alpha]
        })
        .collect();
    let around = *pixels.last()?;
    let differs = |x: usize, y: usize| pixels[y * width + x] != around;
    let columns = |x: &usize| (0..height).any(|y| differs(*x, y));
    let rows = |y: &usize| (0..width).any(|x| differs(x, *y));
    let (left, right) = ((0..width).find(columns), (0..width).rfind(columns));
    let (top, bottom) = ((0..height).find(rows), (0..height).rfind(rows));
    let (left, right, top, bottom) = (left?, right?, top?, bottom?);
    let inside = |index: usize| {
        (left..=right).contains(&(index % width)) && (top..=bottom).contains(&(index / width))
    };
    let mut index = 0;
    pixels.retain(|_| {
        index += 1;
        inside(index - 1)
    });
    Some(Picture {
        width: (right - left + 1) as u32,
        height: (bottom - top + 1) as u32,
        pixels: pixels.concat(),
    })
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader, Read},
        process::{Child, Command as Process, Stdio},
    };

    use super::*;

    #[test]
    fn a_picture_is_only_as_large_as_the_icon() {
        // Half transparent red in blue, green, red, alpha, with nothing around it.
        let mut data = vec![0; 8 * 8 * 4];
        for (x, y) in [(2, 1), (4, 3)] {
            let at = (y * 8 + x) * 4;
            data[at..at + 4].copy_from_slice(&[0, 0, 128, 128]);
        }
        let picture = to_picture((8, 8), 32, false, &data).unwrap();
        assert_eq!((picture.width, picture.height), (3, 3));
        assert_eq!(picture.pixels[..8], [255, 0, 0, 128, 0, 0, 0, 0]);
        // The last byte says nothing without an alpha.
        let picture = to_picture((8, 8), 24, false, &data).unwrap();
        assert_eq!(picture.pixels[..8], [128, 0, 0, 255, 0, 0, 0, 255]);
        assert_eq!(to_picture((8, 8), 32, false, &[0; 256]), None);
        assert_eq!(to_picture((8, 8), 32, false, &[0; 200]), None);
    }

    #[test]
    fn the_menu_has_all_ways_to_click() {
        let clicks: Vec<_> = menu().iter().map(|it| Click::numbered(it.id)).collect();
        assert_eq!(
            clicks,
            [Click::Single, Click::Double, Click::Right].map(Some)
        );
        assert_eq!(window(&key(8_388_615)), Some(8_388_615));
        assert_eq!(window(":1.42/StatusNotifierItem"), None);
    }

    /// An X server without a screen.
    struct Server(Child, String);

    impl Server {
        fn start() -> Self {
            let mut server = Process::new("Xvfb")
                .args(["-displayfd", "1", "-nolisten", "tcp"])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .expect("Xvfb is installed");
            let mut number = String::new();
            let out = BufReader::new(server.stdout.take().unwrap());
            out.take(8).read_line(&mut number).unwrap();
            Self(server, format!(":{}", number.trim()))
        }
    }

    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// Wait for something to be there.
    fn until<T>(what: &str, mut find: impl FnMut() -> Option<T>) -> T {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(10) {
            if let Some(found) = find() {
                return found;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("no {what}");
    }

    #[test]
    fn an_old_app_has_an_icon_that_takes_clicks() {
        let server = Server::start();
        let start = || OldTray::start(server.1.clone(), [255; 3]).unwrap();
        let tray = start();
        let (app, screen) = x11rb::connect(Some(&server.1)).unwrap();
        let root = app.setup().roots[screen].root;
        let atoms = Atoms::new(&app).unwrap().reply().unwrap();
        let name = format!("_NET_SYSTEM_TRAY_S{screen}");
        let name = app.intern_atom(false, name.as_bytes()).unwrap();
        let name = name.reply().unwrap().atom;
        let owner = || {
            let owner = app.get_selection_owner(name).unwrap().reply().unwrap();
            Some(owner.owner).filter(|owner| *owner != NONE)
        };
        let owner = until("tray", owner);

        // A red window with a name.
        let icon = app.generate_id().unwrap();
        let look = CreateWindowAux::new()
            .background_pixel(0x00ff_0000)
            .event_mask(EventMask::BUTTON_PRESS);
        let kind = WindowClass::INPUT_OUTPUT;
        app.create_window(0, icon, root, 0, 0, 10, 10, 0, kind, 0, &look)
            .unwrap();
        let (replace, class) = (PropMode::REPLACE, b"chat\0Chat\0");
        app.change_property8(replace, icon, AtomEnum::WM_CLASS, AtomEnum::STRING, class)
            .unwrap();
        // It has to be more than one color, as the rest would be cut off.
        let dot = app.generate_id().unwrap();
        let look = CreateWindowAux::new().background_pixel(0x0000_00ff);
        app.create_window(0, dot, icon, 8, 8, 16, 16, 0, kind, 0, &look)
            .unwrap();
        app.map_window(dot).unwrap();
        let wish = [CURRENT_TIME, REQUEST_DOCK, icon, 0, 0];
        let wish = ClientMessageEvent::new(32, owner, atoms._NET_SYSTEM_TRAY_OPCODE, wish);
        app.send_event(false, owner, EventMask::NO_EVENT, wish)
            .unwrap();
        app.flush().unwrap();

        let items = || {
            tray.updates.updates().into_iter().find_map(|update| {
                let Update::Items(items) = update else {
                    return None;
                };
                Some(items)
            })
        };
        let all = until("icon", items);
        let [item] = &all[..] else {
            panic!("{all:?}");
        };
        assert_eq!((item.title.as_str(), item.owner.name()), ("Chat", "Chat"));
        assert_eq!(item.owner.process, Some(std::process::id()));
        let picture = item.icon.picture.as_ref().unwrap();
        assert_eq!((picture.width, picture.height), (16, 16));
        assert_eq!(picture.pixels[..4], [0, 0, 255, 255]);

        // Clicks arrive in the middle of it.
        tray.choose(icon, Click::Right as i32);
        let press = || match app.poll_for_event().unwrap()? {
            Event::ButtonPress(press) => Some(press),
            _ => None,
        };
        let press = until("click", press);
        assert_eq!((press.detail, press.event_x, press.event_y), (3, 32, 32));
        // The wheel is buttons, too.
        tray.click_other(icon);
        for (steps, is_sideways) in [(-2, false), (1, false), (-1, true), (1, true)] {
            tray.scroll(icon, Turn { steps, is_sideways });
        }
        for button in [2, 4, 4, 5, 6, 7] {
            let press = || match app.poll_for_event().unwrap()? {
                Event::ButtonPress(press) => Some(press),
                _ => None,
            };
            assert_eq!(until("button", press).detail, button);
        }

        // A menu gets the size that it has as its limits.
        let menu = app.generate_id().unwrap();
        let look = CreateWindowAux::new().override_redirect(1);
        app.create_window(0, menu, root, 0, 0, 10, 10, 0, kind, 0, &look)
            .unwrap();
        let size = ConfigureWindowAux::new().width(120).height(80);
        app.configure_window(menu, &size).unwrap();
        app.flush().unwrap();
        let has_limits = || {
            let hints = WmSizeHints::get_normal_hints(&app, menu).unwrap();
            let hints = hints.reply().unwrap()?;
            let is_right = (hints.min_size, hints.max_size) == (Some((120, 80)), Some((120, 80)));
            is_right.then_some(())
        };
        until("limits", has_limits);

        // It is there for the next tray as well, but not without its app.
        let next = start();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(next.updates.updates(), []);
        drop(tray);
        let is_new = || {
            let own = app.get_selection_owner(name).unwrap().reply().unwrap();
            (own.owner != owner && own.owner != NONE).then_some(own.owner)
        };
        let owner = until("other tray", is_new);
        let wish = ClientMessageEvent {
            window: owner,
            ..wish
        };
        app.send_event(false, owner, EventMask::NO_EVENT, wish)
            .unwrap();
        app.flush().unwrap();
        let count = || match next.updates.updates().pop()? {
            Update::Items(items) => Some(items.len()),
            _ => None,
        };
        assert_eq!(until("icon", count), 1);
        drop(app);
        assert_eq!(until("end", count), 0);
    }
}
