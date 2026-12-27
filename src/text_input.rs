//! Notices when an app has a text field to type in.
//!
//! Smithay tells apps to report their text fields only while there is an input method such
//! as fcitx5. The on-screen keyboard needs the reports as well, so without an input method
//! this does it instead.

use std::time::{Duration, Instant};

use smithay::{
    backend::input::TouchSlot,
    reexports::{
        calloop::{
            timer::{TimeoutAction, Timer},
            RegistrationToken,
        },
        wayland_protocols::wp::text_input::zv3::server::{
            zwp_text_input_manager_v3::{self, ZwpTextInputManagerV3},
            zwp_text_input_v3::{Request, ZwpTextInputV3},
        },
        wayland_server::{
            backend::ClientId, delegate_global_dispatch, protocol::wl_surface::WlSurface, Client,
            DataInit, Dispatch, DisplayHandle, Resource,
        },
    },
    utils::{Logical, Point},
    wayland::text_input::{TextInputManagerState, TextInputUserData},
};

use crate::{config::ShowKeys, state::App, typing_help::About};

/// How long apps get after a tap to say whether there is still a text field. Some do not repeat
/// it when the same field is tapped again, and others turn it on and off once more.
const SETTLE_TIME: Duration = Duration::from_millis(150);
/// A text field that takes longer than this to appear is not because of the tap.
const TAP_TIME: Duration = Duration::from_secs(1);
/// Between two fields there can be a moment without any.
const HIDE_DELAY: Duration = Duration::from_millis(300);
/// Touches that are longer or move further are not taps.
const LONGEST_TAP: Duration = Duration::from_millis(500);
const MOST_MOVE: f64 = 16.0;

/// The text fields of the program that has the keys.
#[derive(Debug, Default)]
pub struct TextFields {
    /// What tapwm asked for text fields, and for which surface.
    entered: Vec<(ZwpTextInputV3, WlSurface)>,
    /// What every program said so far.
    inputs: Vec<Input>,
    /// There is a text field to type in.
    active: Option<ZwpTextInputV3>,
    about: About,
    /// It appeared since the last check.
    is_new: bool,
    pub tap: Tap,
    /// Whose window was last tapped, and when.
    tapped: Option<(ClientId, Instant)>,
    /// A program asked for the keyboard after it was touched.
    asked: bool,
    timer: Option<RegistrationToken>,
}

#[derive(Debug)]
struct Input {
    object: ZwpTextInputV3,
    /// How often it said something as a whole. Answers have to say to which of them they belong.
    commits: u32,
    /// What it said since then.
    next: Next,
}

#[derive(Debug, Default)]
struct Next {
    /// The text field turns on or off.
    turn: Option<bool>,
    about: About,
}

impl TextFields {
    pub fn is_active(&self) -> bool {
        self.active.as_ref().is_some_and(Resource::is_alive)
    }

    /// The text field to type in.
    pub fn field(&self) -> Option<(&ZwpTextInputV3, &About)> {
        let active = self.active.as_ref().filter(|input| input.is_alive())?;
        Some((active, &self.about))
    }

    pub fn commits(&self, input: &ZwpTextInputV3) -> u32 {
        let mut inputs = self.inputs.iter();
        let known = inputs.find(|known| known.object == *input);
        known.map_or(0, |known| known.commits)
    }

    fn input_mut(&mut self, object: &ZwpTextInputV3) -> &mut Input {
        let index = self.inputs.iter().position(|known| known.object == *object);
        let index = index.unwrap_or_else(|| {
            self.inputs.push(Input {
                object: object.clone(),
                commits: 0,
                next: Next::default(),
            });
            self.inputs.len() - 1
        });
        &mut self.inputs[index]
    }

    /// Whether the text field itself was tapped, rather than something else in the program. Forgets
    /// the tap.
    fn take_tap(&mut self, focused: Option<&WlSurface>) -> bool {
        let asked = std::mem::take(&mut self.asked);
        let tapped = self.tapped.take().is_some_and(|(client, _)| {
            let focused = focused.and_then(Resource::client);
            focused.is_some_and(|focused| focused.id() == client)
        });
        match &self.active {
            Some(input) if can_ask(input) => asked,
            _ => tapped,
        }
    }
}

/// Programs with version 2 say when a text field was tapped, by asking for the keyboard. With
/// others, a tap anywhere in their window counts if there is a text field afterwards.
fn can_ask(input: &ZwpTextInputV3) -> bool {
    input.version() >= 2
}

/// A touch that may be a tap on an app.
#[derive(Debug, Default)]
pub struct Tap {
    finger: Option<Finger>,
    /// Whose window was last touched, and when.
    touched: Option<(ClientId, Instant)>,
}

#[derive(Debug)]
struct Finger {
    slot: TouchSlot,
    pos: Point<f64, Logical>,
    time: Duration,
    /// Whose window it is on.
    client: ClientId,
}

impl Tap {
    pub fn down(
        &mut self,
        slot: TouchSlot,
        pos: Point<f64, Logical>,
        time: Duration,
        client: Option<ClientId>,
    ) {
        let finger = |client| Finger {
            slot,
            pos,
            time,
            client,
        };
        // The last one counts, as fingers of the other hand can rest somewhere.
        self.touched = client.clone().map(|client| (client, Instant::now()));
        self.finger = client.map(finger);
    }

    pub fn moved(&mut self, slot: TouchSlot, pos: Point<f64, Logical>) {
        self.finger.take_if(|finger| {
            let way = pos - finger.pos;
            finger.slot == slot && way.x.hypot(way.y) > MOST_MOVE
        });
    }

    /// Returns whose window was tapped, if it was a tap.
    pub fn up(&mut self, slot: TouchSlot, time: Duration) -> Option<ClientId> {
        let finger = self.finger.take_if(|finger| finger.slot == slot)?;
        (time.saturating_sub(finger.time) <= LONGEST_TAP).then_some(finger.client)
    }

    /// It became a gesture.
    pub fn cancel(&mut self) {
        self.finger = None;
    }

    /// Whether a program may be doing something because of a touch on its window.
    fn is_recent_on(&self, client: &Client) -> bool {
        let touched = self.touched.as_ref();
        touched.is_some_and(|(id, at)| *id == client.id() && at.elapsed() < TAP_TIME)
    }
}

/// In place of Smithay, whose version 1 lacks the requests to show and hide the keyboard.
pub fn create_global(display: &DisplayHandle) {
    display.create_global::<App, ZwpTextInputManagerV3, _>(2, ());
}

impl App {
    /// Something else has the keys now.
    pub fn text_focus_changed(&mut self, focused: Option<&WlSurface>) {
        self.leave_text_fields();
        for input in &mut self.text_fields.inputs {
            input.next = Next::default();
        }
        self.enter_text_fields(focused);
        self.tell_about_text_field();
        self.text_field_changed();
    }

    /// Before Smithay says the same for an input method.
    pub fn leave_text_fields(&mut self) {
        self.text_fields.active = None;
        for (input, surface) in std::mem::take(&mut self.text_fields.entered) {
            if input.is_alive() && surface.is_alive() {
                input.leave(&surface);
            }
        }
    }

    /// Ask the program of this surface for its text fields.
    pub fn enter_text_fields(&mut self, focused: Option<&WlSurface>) {
        let Some(surface) = focused.filter(|surface| surface.is_alive()) else {
            return;
        };
        if self.input_method.is_there() {
            return;
        }
        let Some(client) = surface.client() else {
            return;
        };
        // Smithay keeps them to itself, so look for them.
        let mut ids = Vec::new();
        let display = &self.display;
        let _ = display
            .backend_handle()
            .with_all_objects_for(client.id(), |id| {
                if id.interface().name == ZwpTextInputV3::interface().name {
                    ids.push(id);
                }
            });
        for id in ids {
            let Ok(input) = ZwpTextInputV3::from_id(display, id) else {
                continue;
            };
            let entered = &mut self.text_fields.entered;
            if entered.iter().all(|(known, _)| *known != input) {
                input.enter(surface);
                entered.push((input, surface.clone()));
            }
        }
    }

    pub fn enter_focused_text_fields(&mut self) {
        let focus = self.keyboard.current_focus();
        self.enter_text_fields(focus.as_ref());
    }

    fn text_input_request(&mut self, input: &ZwpTextInputV3, request: &Request) {
        let fields = &mut self.text_fields;
        match request {
            Request::Enable => {
                fields.input_mut(input).next = Next {
                    turn: Some(true),
                    ..Next::default()
                }
            }
            Request::Disable => fields.input_mut(input).next.turn = Some(false),
            Request::SetSurroundingText {
                text,
                cursor,
                anchor,
            } => {
                let place = |at: i32| u32::try_from(at).unwrap_or(0);
                let text = (text.clone(), place(*cursor), place(*anchor));
                fields.input_mut(input).next.about.text = Some(text);
            }
            Request::SetContentType { hint, purpose } => {
                fields.input_mut(input).next.about.content = Some((*hint, *purpose));
            }
            Request::Commit => {
                let known = fields.input_mut(input);
                known.commits = known.commits.wrapping_add(1);
                let next = std::mem::take(&mut known.next);
                if !self.input_method.is_there() {
                    // Chromium says nothing more before it has an answer.
                    input.done(known.commits);
                }
                match next.turn {
                    Some(true) => {
                        // Those of other programs have to wait for the keys.
                        let focus = self.keyboard.current_focus();
                        if !focus.is_some_and(|focus| focus.id().same_client_as(&input.id())) {
                            return;
                        }
                        fields.is_new |= fields.active.is_none();
                        fields.active = Some(input.clone());
                        fields.about = next.about;
                    }
                    Some(false) => {
                        fields.active.take_if(|active| active == input);
                    }
                    None if fields.active.as_ref() == Some(input) => {
                        let About { text, content } = next.about;
                        fields.about.text = text.or(fields.about.text.take());
                        fields.about.content = content.or(fields.about.content.take());
                    }
                    None => return,
                }
                self.tell_about_text_field();
                if next.turn.is_some() {
                    self.text_field_changed();
                }
            }
            Request::ShowInputPanel => {
                let client = input.client();
                if client.is_some_and(|client| fields.tap.is_recent_on(&client)) {
                    fields.asked = true;
                    self.check_text_field_after(SETTLE_TIME);
                }
            }
            // Leaving the text field hides the keyboard anyway.
            _ => {}
        }
    }

    /// A finger tapped a window of this program.
    pub fn tapped_app(&mut self, client: ClientId) {
        let focus = self.keyboard.current_focus();
        let focused = focus.and_then(|surface| surface.client());
        if focused.is_none_or(|focused| focused.id() != client) {
            return;
        }
        self.text_fields.tapped = Some((client, Instant::now()));
        self.check_text_field_after(SETTLE_TIME);
    }

    /// There may be a text field now, or none any more.
    pub fn text_field_changed(&mut self) {
        let fields = &self.text_fields;
        let tapped = fields.tapped.as_ref();
        let was_tapped = tapped.is_some_and(|(_, at)| at.elapsed() < TAP_TIME);
        if !fields.is_active() {
            self.check_text_field_after(HIDE_DELAY);
        } else if was_tapped || fields.is_new {
            self.check_text_field_after(SETTLE_TIME);
        }
    }

    fn check_text_field_after(&mut self, time: Duration) {
        if !self.config.on_screen_keyboard_auto.is_for_text() {
            return;
        }
        if let Some(timer) = self.text_fields.timer.take() {
            self.loop_handle.remove(timer);
        }
        let timer = Timer::from_duration(time);
        let timer = self.loop_handle.insert_source(timer, |_, _, app| {
            app.text_fields.timer = None;
            app.check_text_field();
            TimeoutAction::Drop
        });
        self.text_fields.timer = timer.ok();
    }

    /// Show or hide the on-screen keyboard as the text field needs it.
    fn check_text_field(&mut self) {
        let focus = self.keyboard.current_focus();
        let was_tapped = self.text_fields.take_tap(focus.as_ref());
        let is_new = std::mem::take(&mut self.text_fields.is_new);
        let is_called_for =
            was_tapped || is_new && self.config.on_screen_keyboard_auto == ShowKeys::Focus;
        let has_field = if self.lock.is_locked() {
            if self.lock.keys.is_some() {
                return;
            }
            // Other lock screens do not say so, but have nothing else to tap.
            was_tapped || self.is_on_screen_keyboard_wanted()
        } else {
            self.text_fields.is_active()
        };
        if !has_field {
            self.hide_keys_for_text();
        } else if is_called_for && self.keyboards.is_away() {
            self.show_keys_for_text();
        }
    }
}

// The same as `delegate_text_input_manager`, except for noticing the text fields.
delegate_global_dispatch!(App: [ZwpTextInputManagerV3: ()] => TextInputManagerState);

impl Dispatch<ZwpTextInputManagerV3, ()> for App {
    fn request(
        app: &mut Self,
        client: &Client,
        resource: &ZwpTextInputManagerV3,
        request: zwp_text_input_manager_v3::Request,
        data: &(),
        display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        <TextInputManagerState as Dispatch<ZwpTextInputManagerV3, (), App>>::request(
            app, client, resource, request, data, display, data_init,
        );
        let focus = app.keyboard.current_focus();
        if focus.is_some_and(|surface| surface.client().as_ref() == Some(client)) {
            app.enter_focused_text_fields();
        }
    }
}

impl Dispatch<ZwpTextInputV3, TextInputUserData> for App {
    fn request(
        app: &mut Self,
        client: &Client,
        resource: &ZwpTextInputV3,
        request: Request,
        data: &TextInputUserData,
        display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        app.text_input_request(resource, &request);
        if matches!(
            request,
            Request::SetAvailableActions { .. } | Request::ShowInputPanel | Request::HideInputPanel
        ) {
            // Smithay only knows version 1.
            return;
        }
        <TextInputManagerState as Dispatch<ZwpTextInputV3, TextInputUserData, App>>::request(
            app, client, resource, request, data, display, data_init,
        );
    }

    fn destroyed(
        app: &mut Self,
        client: ClientId,
        resource: &ZwpTextInputV3,
        data: &TextInputUserData,
    ) {
        let fields = &mut app.text_fields;
        fields.entered.retain(|(input, _)| input != resource);
        fields.inputs.retain(|input| input.object != *resource);
        if fields.active.take_if(|active| active == resource).is_some() {
            app.tell_about_text_field();
            app.text_field_changed();
        }
        <TextInputManagerState as Dispatch<ZwpTextInputV3, TextInputUserData, App>>::destroyed(
            app, client, resource, data,
        );
    }
}
