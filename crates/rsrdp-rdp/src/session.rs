use crate::{Command, Event, Input, Viewport, clipboard, errors};
use ironrdp_client::config::Config;
use ironrdp_client::output_channel::{OutputEventReceiver, OutputEventSender, output_channel};
use ironrdp_client::rdp::RdpClient;
use rsrdp_platform::drives::{Change, Drives};
use std::{convert::Infallible, time::Duration};
use tokio::{sync::watch, time::timeout};

type Factory = Option<Box<dyn ironrdp_rdpdr::backend::RdpdrBackendFactory + Send>>;

const DEBOUNCE: Duration = Duration::from_millis(200);
/// Servers that never announce a completed logon can still be resized after this long.
const LOGON_GRACE: Duration = Duration::from_secs(10);

/// The latest size of the local view; `None` until it has been laid out.
pub type Viewports = watch::Receiver<Option<Viewport>>;

/// Whether the desktop can be resized. A resize sent before logon completes is ignored by
/// Windows, which makes IronRDP reconnect and sign in again after a long timeout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Connecting,
    Connected,
    Ready,
    /// The server could not resize in place; asking again would reconnect again.
    Fixed,
}

impl Stage {
    fn after(self, event: &Event) -> Stage {
        match (self, event) {
            (Stage::Fixed, _) | (_, Event::DisplayResizeFallback(_)) => Stage::Fixed,
            (_, Event::LoginComplete) => Stage::Ready,
            (Stage::Connecting, Event::Connected) => Stage::Connected,
            _ => self,
        }
    }
}

pub async fn run(
    config: Config,
    drives: Drives,
    endpoint: Option<clipboard::Endpoint>,
    viewports: Viewports,
    ready: impl FnOnce(Input),
    receive: impl FnMut(Event),
) -> Result<(), String> {
    let (tx, rx) = output_channel(64);
    let Drives { factory, hotplug } = drives;
    let client = client(config, tx, factory, endpoint.as_ref());
    let input = client.input_sender();
    ready(input.clone());
    let _watcher = hotplug.watch(redirect(input.clone()));
    let result = drive(client, rx, viewports, input, receive).await;
    if let Some(peer) = endpoint {
        peer.hub.lock().leave(peer.id);
    }
    result
}

/// Passes drives plugged in or removed on to the server.
fn redirect(input: Input) -> impl FnMut(Change) -> bool + Send {
    move |change| {
        let command = match change {
            Change::Added { device_id, name } => Command::AddRdpdrDrive { device_id, name },
            Change::Removed { device_id } => Command::RemoveRdpdrDrive { device_id },
        };
        input.try_send(command).is_ok()
    }
}

fn client(config: Config, tx: OutputEventSender, drives: Factory, peer: Option<&clipboard::Endpoint>) -> RdpClient {
    let mut client = RdpClient::new(config, tx).with_desktop_updates();
    if let Some(factory) = drives {
        client = client.with_rdpdr_backend_factory(factory);
    }
    if let Some(peer) = peer {
        peer.hub.lock().join(peer.id, client.input_sender());
        client = client.with_cliprdr_backend_factory(Box::new(peer.clone()));
    }
    client
}

async fn drive(
    client: RdpClient,
    rx: OutputEventReceiver,
    viewports: Viewports,
    input: Input,
    receive: impl FnMut(Event),
) -> Result<(), String> {
    let (stage, watching) = watch::channel(Stage::Connecting);
    let session = async { tokio::join!(client.run(), drain(rx, stage, receive)).1 };
    let resizing = async {
        follow(viewports, watching, input).await;
        std::future::pending::<Infallible>().await
    };
    tokio::select! {
        result = session => result,
        never = resizing => match never {},
    }
}

async fn drain(
    mut rx: OutputEventReceiver,
    stage: watch::Sender<Stage>,
    mut receive: impl FnMut(Event),
) -> Result<(), String> {
    while let Some(event) = rx.recv().await {
        stage.send_if_modified(|current| {
            let next = current.after(&event);
            std::mem::replace(current, next) != next
        });
        match event {
            Event::ConnectionFailure(e) => return Err(errors::chain(&e)),
            Event::Terminated(end) => return end.map(drop).map_err(|e| errors::chain(&e)),
            other => receive(other),
        }
    }
    Ok(())
}

/// Forwards debounced view size changes to the server once it is able to apply them.
/// The receiver must already have seen the size the connection was opened with.
async fn follow(mut viewports: Viewports, mut stage: watch::Receiver<Stage>, input: Input) {
    if stage.wait_for(|s| *s != Stage::Connecting).await.is_err() {
        return;
    }
    let _ = timeout(LOGON_GRACE, stage.wait_for(|s| *s != Stage::Connected)).await;
    while viewports.changed().await.is_ok() {
        while let Ok(Ok(())) = timeout(DEBOUNCE, viewports.changed()).await {}
        if *stage.borrow() == Stage::Fixed {
            return;
        }
        if let Some(next) = *viewports.borrow_and_update() {
            resize(&input, next);
        }
    }
}

fn resize(input: &Input, view: Viewport) {
    let Viewport { width, height, scale } = view;
    let _ = input.try_send(Command::Resize { width, height, scale_factor: scale, physical_size: None });
}

#[test]
fn resize_waits_for_logon_and_stops_after_fallback() {
    use ironrdp_client::rdp::DisplayResizeFallbackReason as Reason;
    let connected = Stage::Connecting.after(&Event::Connected);
    assert_eq!(connected, Stage::Connected);
    assert_eq!(connected.after(&Event::LoginComplete), Stage::Ready);
    let fixed = Stage::Ready.after(&Event::DisplayResizeFallback(Reason::CapabilitiesTimedOut));
    assert_eq!(fixed.after(&Event::LoginComplete), Stage::Fixed);
}
