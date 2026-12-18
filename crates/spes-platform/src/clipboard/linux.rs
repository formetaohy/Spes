use super::{ClipboardCommand, TransferData, encode_png};
use clipboard_rs::{Clipboard, ClipboardContent, ClipboardContext};
use std::sync::mpsc::{Sender, channel};
use std::thread;

pub(super) fn spawn_watcher(sender: Sender<ClipboardCommand>) {
    if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty())
        && spawn_wayland_watcher(sender.clone())
    {
        return;
    }
    assert!(
        spawn_x11_watcher(sender),
        "the Linux clipboard exposes an XFixes or Wayland data-control watcher"
    );
}

fn spawn_wayland_watcher(sender: Sender<ClipboardCommand>) -> bool {
    let (ready_sender, ready_receiver) = channel();
    thread::Builder::new()
        .name("spes-clipboard-wayland".to_string())
        .spawn(move || {
            let mut watcher = match wl_clipboard_rs::watch::Watcher::new(
                wl_clipboard_rs::watch::ClipboardType::Regular,
                wl_clipboard_rs::paste::Seat::Unspecified,
            ) {
                Ok(watcher) => {
                    let _ = ready_sender.send(true);
                    watcher
                }
                Err(_) => {
                    let _ = ready_sender.send(false);
                    return;
                }
            };
            loop {
                match watcher.next_event() {
                    Ok(Some(_)) => {
                        if sender.send(ClipboardCommand::NativeChange).is_err() {
                            break;
                        }
                    }
                    Ok(None) => break,
                    Err(error) => panic!("the Wayland clipboard watcher stays connected: {error}"),
                }
            }
        })
        .expect("the Wayland clipboard watcher thread starts");
    ready_receiver
        .recv()
        .expect("the Wayland clipboard watcher reports readiness")
}

fn spawn_x11_watcher(sender: Sender<ClipboardCommand>) -> bool {
    use x11rb::connection::Connection;
    use x11rb::protocol::Event;
    use x11rb::protocol::xfixes::{self, SelectionEventMask};
    use x11rb::protocol::xproto::ConnectionExt as _;

    let (ready_sender, ready_receiver) = channel();
    thread::Builder::new()
        .name("spes-clipboard-x11".to_string())
        .spawn(move || {
            let (connection, screen_index) = match x11rb::connect(None) {
                Ok(connection) => connection,
                Err(_) => {
                    let _ = ready_sender.send(false);
                    return;
                }
            };
            let root = connection.setup().roots[screen_index].root;
            let clipboard = connection
                .intern_atom(false, b"CLIPBOARD")
                .expect("the X11 clipboard atom request is sent")
                .reply()
                .expect("the X11 clipboard atom resolves")
                .atom;
            xfixes::query_version(&connection, 5, 0)
                .expect("the X11 XFixes version query is sent")
                .reply()
                .expect("the X11 server supports XFixes");
            xfixes::select_selection_input(
                &connection,
                root,
                clipboard,
                SelectionEventMask::SET_SELECTION_OWNER
                    | SelectionEventMask::SELECTION_CLIENT_CLOSE
                    | SelectionEventMask::SELECTION_WINDOW_DESTROY,
            )
            .expect("the X11 selection input request is sent")
            .check()
            .expect("the X11 server watches clipboard selection changes");
            let _ = ready_sender.send(true);
            loop {
                match connection.wait_for_event() {
                    Ok(Event::XfixesSelectionNotify(_)) => {
                        if sender.send(ClipboardCommand::NativeChange).is_err() {
                            break;
                        }
                    }
                    Ok(_) => {}
                    Err(error) => panic!("the X11 clipboard watcher stays connected: {error}"),
                }
            }
        })
        .expect("the X11 clipboard watcher thread starts");
    ready_receiver
        .recv()
        .expect("the X11 clipboard watcher reports readiness")
}

pub(super) fn read_rtf() -> Option<String> {
    let context = ClipboardContext::new().ok()?;
    context.get_rich_text().ok().filter(|text| !text.is_empty())
}

pub(super) fn write_transfer(data: &TransferData) {
    let plain = data.plain_text();
    let rich =
        data.raw_html().is_some() || data.raw_markdown().is_some() || data.raw_rtf().is_some();
    let html = if rich { data.html() } else { None };
    let rtf = if rich { data.rtf() } else { None };
    let image = data.image();
    let files = data.files();
    assert!(
        plain.is_some() || html.is_some() || image.is_some() || !files.is_empty(),
        "validated clipboard data carries a payload"
    );
    let context = ClipboardContext::new().expect("the system clipboard is available");
    let mut contents = Vec::new();
    if let Some(image) = image {
        contents.push(ClipboardContent::Other(
            "image/png".to_string(),
            encode_png(image),
        ));
    }
    if let Some(html) = html {
        contents.push(ClipboardContent::Html(html));
    }
    if let Some(rtf) = rtf {
        contents.push(ClipboardContent::Rtf(rtf));
    }
    if let Some(text) = plain {
        contents.push(ClipboardContent::Text(text));
    }
    if !files.is_empty() {
        contents.push(ClipboardContent::Files(
            files
                .iter()
                .map(|file| file.to_string_lossy().into_owned())
                .collect(),
        ));
    }
    context
        .set(contents)
        .expect("the system clipboard accepts the transfer payload");
}
