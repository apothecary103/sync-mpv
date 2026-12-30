//! The sync-mpv app.
//!
//! The user interface runs on the main thread, as macOS requires. The
//! [`controller`] runs on a second thread with a Tokio runtime, and the two talk
//! through a channel of commands and through [`ui::Ui`].

mod address;
mod controller;
mod media;
mod settings;
mod theme;
mod tls;
mod ui;
mod view;

use std::process::ExitCode;
use std::thread;
use std::time::Duration;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use tokio::sync::mpsc;

use controller::{Command, Controller};

#[expect(
    missing_docs,
    clippy::unwrap_used,
    reason = "slint-build generates this code without documentation and with unwrap"
)]
mod generated {
    slint::include_modules!();
}

pub use generated::*;

fn main() -> ExitCode {
    tls::install_crypto_provider();

    let mut settings = settings::load();
    let invite = invite_from_arguments();

    let window = match AppWindow::new() {
        Ok(window) => window,
        Err(error) => {
            eprintln!("Could not open the window: {error}");
            return ExitCode::FAILURE;
        }
    };

    if let Some(link) = &invite
        && let Some(server) = address::Invite::parse(link).and_then(|invite| invite.server)
    {
        settings.server = server.display();
    }
    window.set_name(SharedString::from(settings.name.as_str()));
    window.set_server(SharedString::from(settings.server.as_str()));
    window.set_invite(SharedString::from(invite.clone().unwrap_or_default()));
    window.set_settings(ui::to_data(&settings));
    let accents: Vec<slint::Color> = settings::ACCENTS
        .iter()
        .map(|accent| theme::swatch(*accent))
        .collect();
    window.set_accents(ModelRc::new(VecModel::from(accents)));
    window
        .global::<MaterialPalette>()
        .set_schemes(theme::schemes(settings.accent_color()));

    let (sender, receiver) = mpsc::unbounded_channel();
    connect_callbacks(&window, &sender);

    let auto_join = invite.is_some() && !settings.name.is_empty();
    if auto_join {
        let _ = sender.send(Command::Join {
            name: settings.name.clone(),
            server: settings.server.clone(),
            invite: invite.unwrap_or_default(),
        });
    }

    let controller = Controller::new(
        ui::Ui::new(window.as_weak()),
        settings,
        receiver,
        sender.clone(),
    );
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("Could not start: {error}");
            return ExitCode::FAILURE;
        }
    };
    let worker = thread::spawn(move || runtime.block_on(controller.run()));

    let result = window.run();

    // Give the controller a moment to quit mpv and leave the room cleanly.
    let _ = sender.send(Command::Quit);
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while !worker.is_finished() && std::time::Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("The window failed: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Returns an invite link from the command line, such as the one a desktop
/// environment passes when the user opens a `sync-mpv://` link.
fn invite_from_arguments() -> Option<String> {
    for argument in std::env::args().skip(1) {
        let is_link = argument.starts_with("sync-mpv://") || argument.contains("/join/");
        if is_link {
            return Some(argument);
        }
        if argument == "--version" || argument == "-V" {
            println!("sync-mpv {}", env!("CARGO_PKG_VERSION"));
            std::process::exit(0);
        }
    }
    None
}

fn connect_callbacks(window: &AppWindow, sender: &mpsc::UnboundedSender<Command>) {
    let send = {
        let sender = sender.clone();
        move |command: Command| {
            let _ = sender.send(command);
        }
    };

    let weak = window.as_weak();
    let to = send.clone();
    window.on_create(move || {
        if let Some(window) = weak.upgrade() {
            to(Command::Create {
                name: window.get_name().to_string(),
                server: window.get_server().to_string(),
            });
        }
    });

    let weak = window.as_weak();
    let to = send.clone();
    window.on_join(move || {
        if let Some(window) = weak.upgrade() {
            to(Command::Join {
                name: window.get_name().to_string(),
                server: window.get_server().to_string(),
                invite: window.get_invite().to_string(),
            });
        }
    });

    let to = send.clone();
    window.on_cancel(move || to(Command::Cancel));
    let to = send.clone();
    window.on_leave(move || to(Command::Leave));
    let to = send.clone();
    window.on_toggle_pause(move || to(Command::TogglePause));
    let to = send.clone();
    window.on_start_now(move || to(Command::StartNow));
    let to = send.clone();
    window.on_seek(move |fraction| to(Command::Seek(fraction)));
    let to = send.clone();
    window.on_choose_missing(move || to(Command::FixPlayer));
    let to = send.clone();
    window.on_add_file(move || to(Command::AddFile));
    let to = send.clone();
    window.on_add_link(move |url| to(Command::AddLink(url.to_string())));
    let to = send.clone();
    window.on_select(move |id| to(Command::Select(id)));
    let to = send.clone();
    window.on_remove(move |id| to(Command::Remove(id)));
    let to = send.clone();
    window.on_send(move |text| to(Command::Send(text.to_string())));
    let to = send.clone();
    window.on_add_folder(move || to(Command::AddFolder));
    let to = send.clone();
    window.on_remove_folder(move |index| {
        to(Command::RemoveFolder(
            usize::try_from(index).unwrap_or(usize::MAX),
        ))
    });

    let weak = window.as_weak();
    let to = send;
    window.on_settings_closed(move |data| {
        let settings = ui::from_data(&data);
        if let Some(window) = weak.upgrade() {
            window.set_name(SharedString::from(settings.name.as_str()));
            window.set_server(SharedString::from(settings.server.as_str()));
        }
        to(Command::Settings(settings));
    });
}
