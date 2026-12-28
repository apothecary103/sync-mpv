//! Sends updates from the controller thread to the user interface thread.
//!
//! Slint models live on the user interface thread. The controller sends plain
//! rows, and the closures below turn them into models there. A list is sent only
//! when it changed, so that a list does not lose its scroll position every time
//! the position of the video changes.

use slint::{ComponentHandle, ModelRc, SharedString, VecModel, Weak};

use crate::settings::Settings;
use crate::{
    AppWindow, ChatRow, ItemRow, MaterialPalette, MemberRow, NowPlaying, Screen, SettingsData,
    theme,
};

/// A handle to the window that works from any thread.
pub struct Ui {
    window: Weak<AppWindow>,
    members: Option<Vec<MemberRow>>,
    items: Option<Vec<ItemRow>>,
    messages: Option<Vec<ChatRow>>,
    now: Option<NowPlaying>,
}

impl Ui {
    /// Wraps a weak handle to the window.
    pub fn new(window: Weak<AppWindow>) -> Ui {
        Ui {
            window,
            members: None,
            items: None,
            messages: None,
            now: None,
        }
    }

    fn with(&self, change: impl FnOnce(AppWindow) + Send + 'static) {
        // An error means the window is closed, and the app is about to end.
        let _ = self.window.upgrade_in_event_loop(change);
    }

    /// Shows the home screen with an error, or none if `error` is empty.
    pub fn home(&self, error: String) {
        self.with(move |window| {
            window.set_error(SharedString::from(error));
            window.set_screen(Screen::Home);
        });
    }

    /// Shows an error on the home screen.
    pub fn error(&self, error: String) {
        self.with(move |window| window.set_error(SharedString::from(error)));
    }

    /// Shows the connecting screen.
    pub fn connecting(&self) {
        self.with(|window| {
            window.set_error(SharedString::new());
            window.set_screen(Screen::Connecting);
        });
    }

    /// Sets the server field to its cleaned form.
    pub fn server(&self, server: String) {
        self.with(move |window| window.set_server(SharedString::from(server)));
    }

    /// Shows the room screen.
    pub fn room(&self, code: String, invite_link: String) {
        self.with(move |window| {
            window.set_code(SharedString::from(code));
            window.set_invite_link(SharedString::from(invite_link));
            window.set_invite(SharedString::new());
            window.set_screen(Screen::Room);
        });
    }

    /// Shows or hides the reconnection banner.
    pub fn reconnecting(&self, reconnecting: bool) {
        self.with(move |window| window.set_reconnecting(reconnecting));
    }

    /// Shows a short message, or hides it if `text` is empty.
    pub fn toast(&self, text: String) {
        self.with(move |window| window.set_toast(SharedString::from(text)));
    }

    /// Empties the chat field after a message was sent.
    pub fn clear_draft(&self) {
        self.with(|window| window.set_draft(SharedString::new()));
    }

    /// Closes the link field after a link was added.
    pub fn close_link(&self) {
        self.with(|window| {
            window.set_link_text(SharedString::new());
            window.set_link_open(false);
        });
    }

    /// Applies the colors made from an accent color.
    pub fn theme(&self, accent: u32) {
        let schemes = theme::schemes(accent);
        self.with(move |window| window.global::<MaterialPalette>().set_schemes(schemes));
    }

    /// Shows the settings.
    pub fn settings(&self, settings: &Settings) {
        let settings = settings.clone();
        self.with(move |window| window.set_settings(to_data(&settings)));
    }

    /// Forgets what was sent, so that the next update sends everything.
    pub fn clear_models(&mut self) {
        self.members = None;
        self.items = None;
        self.messages = None;
        self.now = None;
    }

    /// Sends the parts of the room that changed.
    pub fn update(
        &mut self,
        members: Vec<MemberRow>,
        items: Vec<ItemRow>,
        messages: Vec<ChatRow>,
        now: NowPlaying,
    ) {
        let members = changed(&mut self.members, members);
        let items = changed(&mut self.items, items);
        let messages = changed(&mut self.messages, messages);
        let now = changed(&mut self.now, now);
        if members.is_none() && items.is_none() && messages.is_none() && now.is_none() {
            return;
        }
        self.with(move |window| {
            if let Some(members) = members {
                window.set_members(ModelRc::new(VecModel::from(members)));
            }
            if let Some(items) = items {
                window.set_items(ModelRc::new(VecModel::from(items)));
            }
            if let Some(messages) = messages {
                window.set_messages(ModelRc::new(VecModel::from(messages)));
            }
            if let Some(now) = now {
                window.set_now(now);
            }
        });
    }
}

/// Returns `new` if it differs from what was sent last, and remembers it.
fn changed<T: Clone + PartialEq>(last: &mut Option<T>, new: T) -> Option<T> {
    if last.as_ref() == Some(&new) {
        return None;
    }
    *last = Some(new.clone());
    Some(new)
}

/// Converts settings for the settings dialog.
pub fn to_data(settings: &Settings) -> SettingsData {
    let folders: Vec<SharedString> = settings
        .folders
        .iter()
        .map(|folder| SharedString::from(folder.to_string_lossy().as_ref()))
        .collect();
    SettingsData {
        name: SharedString::from(settings.name.as_str()),
        server: SharedString::from(settings.server.as_str()),
        password: SharedString::from(settings.password.as_str()),
        program: SharedString::from(settings.program.as_str()),
        folders: ModelRc::new(VecModel::from(folders)),
        chat_on_video: settings.chat_on_video,
        accent: i32::try_from(settings.accent).unwrap_or(0),
    }
}

/// Converts the settings dialog back. The folders are left empty, because the
/// controller keeps them and changes them directly.
pub fn from_data(data: &SettingsData) -> Settings {
    Settings {
        name: data.name.trim().to_owned(),
        server: data.server.trim().to_owned(),
        password: data.password.to_string(),
        program: data.program.trim().to_owned(),
        folders: Vec::new(),
        chat_on_video: data.chat_on_video,
        accent: usize::try_from(data.accent).unwrap_or(0),
    }
}
