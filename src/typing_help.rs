//! Tells the on-screen keyboard about the text field, so that it can suggest words.
//!
//! It asks for this in the way of an input method, but does not take any keys. So this is apart
//! from the input method that Smithay knows, of which there can only be one: fcitx5 for example
//! works as if the keyboard had not asked.

use smithay::reexports::{
    wayland_protocols::wp::text_input::zv3::server::zwp_text_input_v3::{
        ContentHint, ContentPurpose, ZwpTextInputV3,
    },
    wayland_protocols_misc::zwp_input_method_v2::server::{
        zwp_input_method_keyboard_grab_v2::{self, ZwpInputMethodKeyboardGrabV2},
        zwp_input_method_v2::{Request, ZwpInputMethodV2},
        zwp_input_popup_surface_v2::{self, ZwpInputPopupSurfaceV2},
    },
    wayland_server::{backend::ClientId, Client, DataInit, Dispatch, DisplayHandle, New, WEnum},
};

use crate::state::App;

/// What an app says about its text field.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct About {
    /// The text around the cursor, and where in it the selection ends and begins, in bytes.
    pub text: Option<(String, u32, u32)>,
    pub content: Option<(WEnum<ContentHint>, WEnum<ContentPurpose>)>,
}

/// The on-screen keyboard, as far as it wants to know about text fields.
#[derive(Debug, Default)]
pub struct TypingHelp {
    keyboard: Option<ZwpInputMethodV2>,
    /// The text field that it knows of.
    known: Option<(ZwpTextInputV3, About)>,
    edit: Edit,
}

/// A change to the text that is not complete yet.
#[derive(Debug, Default)]
struct Edit {
    insert: Option<String>,
    /// Bytes before and after the cursor.
    delete: Option<(u32, u32)>,
}

/// Goes with input methods that Smithay does not know of.
#[derive(Debug)]
pub struct Apart;

impl App {
    /// Take care of an input method, if it is not one for Smithay. That tells the first one to go
    /// if there is a second.
    pub fn add_apart(
        &mut self,
        client: &Client,
        new: New<ZwpInputMethodV2>,
        data_init: &mut DataInit<'_, Self>,
    ) -> Option<New<ZwpInputMethodV2>> {
        let is_taken = self.input_method.is_there();
        // It types already, while others only do that with the keys that they are given.
        let is_keyboard = self.typing_clients.contains_key(&client.id());
        if !is_taken && !is_keyboard {
            // What has the keys also has the suggestions.
            self.dismiss_typing_help();
            return Some(new);
        }
        let method = data_init.init(new, Apart);
        if is_taken {
            method.unavailable();
        } else {
            self.dismiss_typing_help();
            self.typing_help.keyboard = Some(method);
            self.tell_about_text_field();
        }
        None
    }

    fn dismiss_typing_help(&mut self) {
        if let Some(keyboard) = std::mem::take(&mut self.typing_help).keyboard {
            keyboard.unavailable();
        }
    }

    /// Tell the on-screen keyboard what is new about the text field.
    pub fn tell_about_text_field(&mut self) {
        // The lock screen is none of its business.
        let field = self.text_fields.field().filter(|_| !self.lock.is_locked());
        let help = &mut self.typing_help;
        let Some(keyboard) = &help.keyboard else {
            return;
        };
        let field = field.map(|(input, about)| (input.clone(), about.clone()));
        if help.known == field {
            return;
        }
        // Starting over is the only way to say that something is not known any more.
        let same = match (&help.known, &field) {
            (Some((known, old)), Some((input, new)))
                if known == input
                    && (old.text.is_none() || new.text.is_some())
                    && (old.content.is_none() || new.content.is_some()) =>
            {
                Some(old)
            }
            _ => None,
        };
        if same.is_none() {
            help.edit = Edit::default();
            if help.known.is_some() {
                keyboard.deactivate();
            }
        }
        if let Some((_, about)) = &field {
            if same.is_none() {
                keyboard.activate();
            }
            if let Some((text, cursor, anchor)) = &about.text {
                if same.is_none_or(|same| same.text != about.text) {
                    keyboard.surrounding_text(text.clone(), *cursor, *anchor);
                }
            }
            if let Some((WEnum::Value(hint), WEnum::Value(purpose))) = about.content {
                if same.is_none_or(|same| same.content != about.content) {
                    keyboard.content_type(hint, purpose);
                }
            }
        }
        keyboard.done();
        help.known = field;
    }
}

impl Dispatch<ZwpInputMethodV2, Apart> for App {
    fn request(
        app: &mut Self,
        _: &Client,
        method: &ZwpInputMethodV2,
        request: Request,
        _: &Apart,
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let help = &mut app.typing_help;
        let is_current = help.keyboard.as_ref() == Some(method);
        match request {
            // These do nothing, but have to be there.
            Request::GetInputPopupSurface { id, .. } => {
                data_init.init(id, Apart);
            }
            Request::GrabKeyboard { keyboard } => {
                data_init.init(keyboard, Apart);
            }
            Request::CommitString { text } if is_current => help.edit.insert = Some(text),
            Request::DeleteSurroundingText {
                before_length,
                after_length,
            } if is_current => help.edit.delete = Some((before_length, after_length)),
            Request::Commit { .. } if is_current => {
                let edit = std::mem::take(&mut help.edit);
                let Some((input, _)) = &help.known else {
                    return;
                };
                if let Some((before, after)) = edit.delete {
                    input.delete_surrounding_text(before, after);
                }
                if edit.insert.is_some() {
                    input.commit_string(edit.insert);
                }
                input.done(app.text_fields.commits(input));
            }
            _ => {}
        }
    }

    fn destroyed(app: &mut Self, _: ClientId, method: &ZwpInputMethodV2, _: &Apart) {
        if app.typing_help.keyboard.as_ref() == Some(method) {
            app.typing_help = TypingHelp::default();
        }
    }
}

impl Dispatch<ZwpInputMethodKeyboardGrabV2, Apart> for App {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwpInputMethodKeyboardGrabV2,
        _: zwp_input_method_keyboard_grab_v2::Request,
        _: &Apart,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

impl Dispatch<ZwpInputPopupSurfaceV2, Apart> for App {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwpInputPopupSurfaceV2,
        _: zwp_input_popup_surface_v2::Request,
        _: &Apart,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}
