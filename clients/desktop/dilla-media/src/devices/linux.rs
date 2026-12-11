//! What the sound server lists, with monitors and unplugged ports dropped (pure, so it runs under test on any
//! platform), and the ALSA fallback's filter for a machine with no PipeWire or PulseAudio.

use std::collections::HashSet;

use super::Device;

/// One source or sink as the sound server reports it, reduced to what the filters read.
pub(crate) struct ServerNode {
    /// What [`Device::id`] holds: cpal's `pulseaudio:<name>`.
    pub id: String,
    pub description: Option<String>,
    pub name: String,
    /// A source that records a sink's output (`monitor_of_sink_index` is set).
    pub monitor: bool,
    /// The active port's availability: `Some(false)` only for "not available" (an unplugged jack), `None` for no ports
    /// or an unknown state.
    pub port_available: Option<bool>,
}

/// The nodes a person can pick. Monitors are dropped (they record a sink's output, not a device), and so are ports
/// the server reports as unavailable (an unplugged jack). Virtual sources and sinks stay. Server order is kept; equal
/// labels get " (2)", " (3)" so the picker's entries stay distinguishable.
pub(crate) fn visible(nodes: &[ServerNode]) -> Vec<Device> {
    let shown: Vec<(&ServerNode, &str)> = nodes
        .iter()
        .filter(|n| !n.monitor && n.port_available != Some(false))
        .map(|n| (n, n.description.as_deref().unwrap_or(&n.name)))
        .collect();
    let mut used: HashSet<String> = HashSet::new();
    let mut out = Vec::with_capacity(shown.len());
    for (node, label) in shown {
        let mut name = label.to_owned();
        let mut n = 2;
        while !used.insert(name.clone()) {
            name = format!("{label} ({n})");
            n += 1;
        }
        out.push(Device {
            id: node.id.clone(),
            name,
        });
    }
    out
}

/// The id of a default node, or `None` when the server names none (an absent or empty name).
#[cfg(target_os = "linux")]
fn default_id(name: Option<&std::ffi::CStr>) -> Option<String> {
    name.filter(|n| !n.is_empty())
        .map(|n| node_id(&n.to_string_lossy()))
}

/// The ALSA fallback keeps `default` and one `sysdefault:CARD=<x>` per card: the plugin PCMs (`null`, `pulse`, `upmix` …)
/// and the per-card variants (`hw`, `plughw`, `front`, `iec958`, `dsnoop` …) are not devices a person chooses.
pub(crate) fn keep_alsa_pcm(pcm: &str) -> bool {
    pcm == "default"
        || pcm
            .strip_prefix("sysdefault:CARD=")
            .is_some_and(|card| !card.is_empty() && !card.contains(','))
}

/// An ALSA card's label: its name before the first ", " (`"Name, USB Audio"` is `"Name"`).
pub(crate) fn alsa_label(desc_first_line: &str) -> String {
    desc_first_line
        .split_once(", ")
        .map_or(desc_first_line, |(card, _)| card)
        .to_owned()
}

/// A connection to the sound server (PipeWire through pipewire-pulse, or PulseAudio) for listing: the monitor and port
/// flags the filters read are not on cpal's public types.
#[cfg(target_os = "linux")]
pub(crate) struct Server {
    client: pulseaudio::Client,
    /// The last listing got no answer within [`NODES_TIMEOUT`].
    timed_out: std::sync::atomic::AtomicBool,
}

/// The error for a sound server that did not answer in time: a dead connection to the caller.
#[cfg(target_os = "linux")]
fn unanswered() -> cpal::Error {
    cpal::Error::with_message(
        cpal::ErrorKind::HostUnavailable,
        "the sound server did not answer",
    )
}

#[cfg(target_os = "linux")]
impl Server {
    /// Connects. `Client::from_env` has no socket timeout, so it runs on a thread that is abandoned if the server never
    /// answers, as cpal's own pulse host does it.
    pub(crate) fn connect() -> Result<Self, cpal::Error> {
        const INIT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let name = std::ffi::CString::new(format!("dilla-devices-{}", std::process::id()))
                .expect("no NUL in a process id");
            let _ = tx.send(pulseaudio::Client::from_env(&name));
        });
        match rx.recv_timeout(INIT_TIMEOUT) {
            Ok(Ok(client)) => Ok(Self {
                client,
                timed_out: false.into(),
            }),
            Ok(Err(e)) => Err(e.into()),
            Err(_) => Err(unanswered()),
        }
    }

    /// A listing on this connection got no answer in time.
    pub(crate) fn timed_out(&self) -> bool {
        self.timed_out.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The ids (as [`ServerNode::id`]) of the default source and the default sink, from the server itself: cpal's
    /// `default_*_device` waits on the server with no timeout. `None` for a default the server does not name.
    pub(crate) fn defaults(&self) -> Result<(Option<String>, Option<String>), cpal::Error> {
        let client = self.client.clone();
        let info = answered(
            &self.timed_out,
            within(NODES_TIMEOUT, async move { client.server_info().await }),
        )??;
        Ok((
            default_id(info.default_source_name.as_deref()),
            default_id(info.default_sink_name.as_deref()),
        ))
    }

    /// Runs `f` (cpal calls that wait on this server) on a helper thread, giving up after [`NODES_TIMEOUT`] as a
    /// listing does: the thread is abandoned, the connection counts as timed out, and the error is `HostUnavailable`.
    pub(crate) fn ask<T: Send + 'static>(
        &self,
        f: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, cpal::Error> {
        answered(&self.timed_out, off_thread(NODES_TIMEOUT, f))
    }

    /// The inputs (`input`) or the outputs, in the server's order, before filtering. A server that stops answering
    /// reads as `HostUnavailable` after [`NODES_TIMEOUT`], which the caller treats as a dead connection: it drops this
    /// one and connects again.
    pub(crate) fn nodes(&self, input: bool) -> Result<Vec<ServerNode>, cpal::Error> {
        let client = self.client.clone();
        if input {
            let sources = answered(
                &self.timed_out,
                within(NODES_TIMEOUT, async move { client.list_sources().await }),
            )??;
            Ok(sources
                .iter()
                .map(|s| {
                    node(
                        &s.name,
                        s.description.as_deref(),
                        s.monitor_of_sink_index.is_some(),
                        active_port(&s.ports, s.active_port),
                    )
                })
                .collect())
        } else {
            let sinks = answered(
                &self.timed_out,
                within(NODES_TIMEOUT, async move { client.list_sinks().await }),
            )??;
            Ok(sinks
                .iter()
                .map(|s| {
                    node(
                        &s.name,
                        s.description.as_deref(),
                        false,
                        active_port(&s.ports, s.active_port),
                    )
                })
                .collect())
        }
    }
}

/// How long a listing waits for the sound server before the connection counts as dead.
#[cfg(target_os = "linux")]
const NODES_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

/// Runs `fut` on a helper thread and waits up to `dur` for its value; `None` is a timeout. The thread is abandoned
/// if the future never finishes, as in [`Server::connect`].
#[cfg(target_os = "linux")]
pub(crate) fn within<T: Send + 'static>(
    dur: std::time::Duration,
    fut: impl std::future::Future<Output = T> + Send + 'static,
) -> Option<T> {
    off_thread(dur, move || futures::executor::block_on(fut))
}

/// [`within`] for a blocking call.
#[cfg(target_os = "linux")]
pub(crate) fn off_thread<T: Send + 'static>(
    dur: std::time::Duration,
    f: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(dur).ok()
}

/// A wait's value, or (for `None`, a timeout) [`unanswered`] with `timed_out` set, so the caller starts its backoff.
#[cfg(target_os = "linux")]
pub(crate) fn answered<T>(
    timed_out: &std::sync::atomic::AtomicBool,
    got: Option<T>,
) -> Result<T, cpal::Error> {
    got.ok_or_else(|| {
        timed_out.store(true, std::sync::atomic::Ordering::Relaxed);
        unanswered()
    })
}

/// [`ServerNode::id`] for a node's server name: cpal's `pulseaudio:<name>`.
#[cfg(target_os = "linux")]
fn node_id(name: &str) -> String {
    cpal::DeviceId::new(cpal::HostId::PulseAudio, name).to_string()
}

/// A listing through the sound server: the defaults first, then the sources and the sinks. Any failure (a timeout
/// included) fails the whole listing with its kind. A default is the listed node of that id, named as cpal names it
/// (its description, else its name); `None` when the server names no default or one it did not list.
pub(crate) fn server_listing(
    defaults: impl FnOnce() -> Result<(Option<String>, Option<String>), cpal::Error>,
    nodes: impl Fn(bool) -> Result<Vec<ServerNode>, cpal::Error>,
) -> Result<super::Listing, cpal::ErrorKind> {
    let (default_source, default_sink) = defaults().map_err(|e| e.kind())?;
    let sources = nodes(true).map_err(|e| e.kind())?;
    let sinks = nodes(false).map_err(|e| e.kind())?;
    let default = |id: Option<String>, among: &[ServerNode]| {
        let id = id?;
        among.iter().find(|n| n.id == id).map(|n| Device {
            id: n.id.clone(),
            name: n.description.clone().unwrap_or_else(|| n.name.clone()),
        })
    };
    let present = sources.iter().chain(&sinks).map(|n| n.id.clone()).collect();
    Ok(super::Listing {
        list: super::DeviceList {
            inputs: visible(&sources),
            outputs: visible(&sinks),
            default_input: default(default_source, &sources),
            default_output: default(default_sink, &sinks),
            fallback: false,
        },
        present: Some(present),
    })
}

#[cfg(target_os = "linux")]
fn active_port(ports: &[pulseaudio::protocol::port_info::PortInfo], active: usize) -> Option<bool> {
    use pulseaudio::protocol::port_info::PortAvailable;
    match ports.get(active)?.available {
        PortAvailable::No => Some(false),
        PortAvailable::Yes => Some(true),
        PortAvailable::Unknown => None,
    }
}

#[cfg(target_os = "linux")]
fn node(
    name: &std::ffi::CStr,
    description: Option<&std::ffi::CStr>,
    monitor: bool,
    port_available: Option<bool>,
) -> ServerNode {
    let name = name.to_string_lossy().into_owned();
    ServerNode {
        id: node_id(&name),
        description: description.map(|d| d.to_string_lossy().into_owned()),
        name,
        monitor,
        port_available,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn within_gives_up_on_a_future_that_never_finishes() {
        let started = std::time::Instant::now();
        let got = within(
            std::time::Duration::from_millis(50),
            futures::future::pending::<()>(),
        );
        assert!(got.is_none());
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn within_returns_a_ready_value() {
        assert_eq!(
            within(std::time::Duration::from_secs(1), async { 7 }),
            Some(7)
        );
    }

    fn node(name: &str, description: Option<&str>) -> ServerNode {
        ServerNode {
            id: format!("pulseaudio:{name}"),
            description: description.map(str::to_owned),
            name: name.to_owned(),
            monitor: false,
            port_available: None,
        }
    }

    #[test]
    fn a_server_listing_takes_its_defaults_from_the_server() {
        let got = server_listing(
            || {
                Ok((
                    Some("pulseaudio:mic".to_owned()),
                    Some("pulseaudio:gone".to_owned()),
                ))
            },
            |input| {
                Ok(if input {
                    vec![node("mic", Some("Mic"))]
                } else {
                    vec![node("spk", None)]
                })
            },
        )
        .unwrap();
        let default_input = got.list.default_input.unwrap();
        assert_eq!(
            (default_input.id.as_str(), default_input.name.as_str()),
            ("pulseaudio:mic", "Mic")
        );
        assert!(
            got.list.default_output.is_none(),
            "a default the server did not list"
        );
        assert_eq!(got.present.unwrap().len(), 2);
    }

    #[test]
    fn a_server_listing_fails_whole_when_the_defaults_fail() {
        let asked = std::cell::Cell::new(0);
        let got = server_listing(
            || {
                Err(cpal::Error::with_message(
                    cpal::ErrorKind::HostUnavailable,
                    "no answer",
                ))
            },
            |_| {
                asked.set(asked.get() + 1);
                Ok(Vec::new())
            },
        );
        assert!(matches!(got, Err(cpal::ErrorKind::HostUnavailable)));
        assert_eq!(asked.get(), 0, "no node listing after a failed default");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_wait_that_times_out_is_unanswered_and_marks_the_connection() {
        let timed_out = std::sync::atomic::AtomicBool::new(false);
        let got = answered(
            &timed_out,
            within(
                std::time::Duration::from_millis(50),
                futures::future::pending::<()>(),
            ),
        );
        assert!(matches!(
            got.map_err(|e| e.kind()),
            Err(cpal::ErrorKind::HostUnavailable)
        ));
        assert!(timed_out.load(std::sync::atomic::Ordering::Relaxed));
        let fine = std::sync::atomic::AtomicBool::new(false);
        assert_eq!(answered(&fine, Some(3)).unwrap(), 3);
        assert!(!fine.load(std::sync::atomic::Ordering::Relaxed));
    }

    #[test]
    fn server_list_matches_the_desktop_applet() {
        let nodes = vec![
            node("usb-headset", Some("USB Headset Pro")),
            ServerNode {
                monitor: true,
                ..node("usb-headset.monitor", Some("Monitor of USB Headset Pro"))
            },
            node("webcam", Some("Webcam Digital Stereo (IEC958)")),
            ServerNode {
                port_available: Some(false),
                ..node("usb-mic", Some("USB Audio Microphone"))
            },
            node("vendor-virtual", Some("Vendor Virtual Microphone")),
        ];
        let shown = visible(&nodes);
        let labels: Vec<&str> = shown.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(
            labels,
            [
                "USB Headset Pro",
                "Webcam Digital Stereo (IEC958)",
                "Vendor Virtual Microphone"
            ]
        );
        assert_eq!(shown[0].id, "pulseaudio:usb-headset");
        assert_eq!(shown[1].id, "pulseaudio:webcam");
        assert_eq!(shown[2].id, "pulseaudio:vendor-virtual");
    }

    // No field marks a node virtual any more: visible() never reads node.virtual, so any ordinary node stands in for one.
    #[test]
    fn a_virtual_source_is_listed_by_its_description() {
        let shown = visible(&[node("logilux_microphone_x", Some("Logilux Microphone"))]);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].name, "Logilux Microphone");
        assert_eq!(shown[0].id, "pulseaudio:logilux_microphone_x");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_empty_default_name_is_no_default() {
        assert_eq!(default_id(Some(c"")), None);
        assert_eq!(default_id(None), None);
        assert_eq!(
            default_id(Some(c"alsa_input.x")),
            Some("pulseaudio:alsa_input.x".to_owned())
        );
    }

    #[test]
    fn unavailable_ports_hide_and_return() {
        let with = |port_available| {
            visible(&[ServerNode {
                port_available,
                ..node("usb-mic", Some("USB Audio Microphone"))
            }])
        };
        assert!(with(Some(false)).is_empty());
        assert_eq!(with(Some(true)).len(), 1);
        assert_eq!(with(None).len(), 1);
    }

    #[test]
    fn a_node_without_a_description_shows_its_name() {
        let shown = visible(&[node("plain-node", None)]);
        assert_eq!(shown[0].name, "plain-node");
    }

    #[test]
    fn equal_descriptions_stay_distinguishable() {
        let shown = visible(&[
            node("first", Some("USB Audio")),
            node("second", Some("USB Audio")),
        ]);
        let labels: Vec<&str> = shown.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(labels, ["USB Audio", "USB Audio (2)"]);
        assert_eq!(shown[1].id, "pulseaudio:second");
    }

    #[test]
    fn alsa_fallback_keeps_one_entry_per_card() {
        let mut hints: Vec<String> = [
            "null",
            "lavrate",
            "samplerate",
            "speexrate",
            "jack",
            "oss",
            "pipewire",
            "pulse",
            "speex",
            "upmix",
            "vdownmix",
            "default",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        for card in ["CardA", "CardB"] {
            hints.push(format!("sysdefault:CARD={card}"));
            for kind in [
                "front",
                "hw",
                "plughw",
                "dsnoop",
                "iec958",
                "hdmi",
                "dmix",
                "surround40",
            ] {
                hints.push(format!("{kind}:CARD={card},DEV=0"));
            }
        }
        assert_eq!(hints.len(), 30);
        let kept: Vec<&str> = hints
            .iter()
            .map(String::as_str)
            .filter(|h| keep_alsa_pcm(h))
            .collect();
        assert_eq!(
            kept,
            ["default", "sysdefault:CARD=CardA", "sysdefault:CARD=CardB"]
        );
    }

    #[test]
    fn alsa_label_is_the_card_name() {
        assert_eq!(alsa_label("CardA Name, USB Audio"), "CardA Name");
        assert_eq!(alsa_label("Single"), "Single");
    }
}
