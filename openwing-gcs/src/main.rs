use std::{error::Error, net::SocketAddr, time::Duration};

use askama::Template;
use axum::{
    Router,
    extract::{
        State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::header,
    response::{Html, IntoResponse},
    routing::get,
};
use openwing_gcs::jsbsim_console::Console;
use serde::{Deserialize, Serialize};
use tokio::{
    net::{TcpListener, UdpSocket},
    sync::{mpsc, oneshot, watch},
};
use tracing::{error, warn};

const TELEMETRY_FIELDS: usize = 21;
const FEET_TO_METRES: f64 = 0.3048;
const FEET_PER_SECOND_TO_METRES_PER_SECOND: f64 = 0.3048;
const DEFAULT_JSBSIM_COMMAND_ADDRESS: &str = "127.0.0.1:1139";
const CONTROL_IO_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_SURFACE_COMMAND: f64 = 0.02;
const MAX_THROTTLE_COMMAND: f64 = 0.6;

#[derive(Clone, Debug, Serialize)]
struct Telemetry {
    time: f64,
    airspeed: f64,
    altitude: f64,
    roll: f64,
    pitch: f64,
    heading: f64,
    roll_rate: f64,
    pitch_rate: f64,
}

#[derive(Clone)]
struct AppState {
    telemetry: watch::Sender<Option<Telemetry>>,
    controls: mpsc::Sender<ControlRequest>,
}

struct ControlRequest {
    command: ControlCommand,
    response: oneshot::Sender<Result<(), String>>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum ControlAxis {
    Pitch,
    Roll,
    Yaw,
    Throttle,
}

impl ControlAxis {
    fn property(self) -> &'static str {
        match self {
            Self::Pitch => "fcs/elevator-cmd-norm",
            Self::Roll => "fcs/aileron-cmd-norm",
            Self::Yaw => "fcs/rudder-cmd-norm",
            Self::Throttle => "fcs/throttle-cmd-norm",
        }
    }

    fn limits(self) -> (f64, f64) {
        match self {
            Self::Throttle => (0.0, MAX_THROTTLE_COMMAND),
            Self::Pitch | Self::Roll | Self::Yaw => (-MAX_SURFACE_COMMAND, MAX_SURFACE_COMMAND),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct ControlCommand {
    axis: ControlAxis,
    value: f64,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum ClientMessage {
    SetControl { axis: ControlAxis, value: f64 },
}

impl ControlCommand {
    fn validate(self) -> Result<Self, String> {
        let (minimum, maximum) = self.axis.limits();
        if !self.value.is_finite() || !(minimum..=maximum).contains(&self.value) {
            return Err(format!(
                "{:?} command must be between {minimum:.3} and {maximum:.3}",
                self.axis
            ));
        }
        Ok(self)
    }
}

#[derive(Template)]
#[template(path = "dashboard.html")]
struct DashboardTemplate;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    tracing_subscriber::fmt::init();

    let udp_address = address_from_env("OW_UDP_BIND", "0.0.0.0:5501")?;
    let http_address = address_from_env("OW_HTTP_BIND", "127.0.0.1:3000")?;
    let command_address =
        address_from_env("OW_JSBSIM_COMMAND_ADDR", DEFAULT_JSBSIM_COMMAND_ADDRESS)?;
    let udp_socket = UdpSocket::bind(udp_address).await?;
    let http_listener = TcpListener::bind(http_address).await?;
    let (telemetry_tx, _) = watch::channel(None);
    let (control_tx, control_rx) = mpsc::channel(16);
    tokio::task::spawn_blocking(move || control_worker(control_rx, command_address));

    let state = AppState {
        telemetry: telemetry_tx.clone(),
        controls: control_tx,
    };
    let app = Router::new()
        .route("/", get(index))
        .route("/ws", get(websocket))
        .route("/assets/dashboard.js", get(javascript))
        .route("/assets/dashboard.css", get(stylesheet))
        .with_state(state);

    tracing::info!(
        udp = %udp_socket.local_addr()?,
        http = %http_listener.local_addr()?,
        "OpenWing GCS listening"
    );

    tokio::select! {
        result = axum::serve(http_listener, app) => result?,
        result = receive_telemetry(udp_socket, telemetry_tx) => result?,
    }

    Ok(())
}

fn address_from_env(name: &str, default: &str) -> Result<SocketAddr, Box<dyn Error>> {
    Ok(std::env::var(name)
        .unwrap_or_else(|_| default.to_owned())
        .parse()?)
}

async fn receive_telemetry(
    socket: UdpSocket,
    telemetry: watch::Sender<Option<Telemetry>>,
) -> Result<(), std::io::Error> {
    let mut buffer = [0_u8; 2048];

    loop {
        let (length, source) = socket.recv_from(&mut buffer).await?;
        let packet = match std::str::from_utf8(&buffer[..length]) {
            Ok(packet) => packet,
            Err(error) => {
                warn!(%source, %error, "Ignoring non-UTF-8 telemetry packet");
                continue;
            }
        };

        match parse_telemetry(packet) {
            Ok(sample) => {
                telemetry.send_replace(Some(sample));
            }
            Err(error) => warn!(%source, %error, "Ignoring malformed telemetry packet"),
        }
    }
}

fn parse_telemetry(packet: &str) -> Result<Telemetry, String> {
    let values = packet
        .split(',')
        .enumerate()
        .map(|(index, value)| {
            let parsed = value
                .trim()
                .parse::<f64>()
                .map_err(|error| format!("field {index} is not a number: {error}"))?;
            if !parsed.is_finite() {
                return Err(format!("field {index} is not finite"));
            }
            Ok(parsed)
        })
        .collect::<Result<Vec<_>, _>>()?;

    if values.len() != TELEMETRY_FIELDS {
        return Err(format!(
            "expected {TELEMETRY_FIELDS} fields, received {}",
            values.len()
        ));
    }

    Ok(Telemetry {
        time: values[1],
        airspeed: values[2] * FEET_PER_SECOND_TO_METRES_PER_SECOND,
        altitude: values[3] * FEET_TO_METRES,
        roll: values[4],
        pitch: values[5],
        heading: values[6],
        roll_rate: values[9],
        pitch_rate: values[10],
    })
}

async fn index() -> impl IntoResponse {
    match DashboardTemplate.render() {
        Ok(page) => Html(page).into_response(),
        Err(error) => {
            error!(%error, "Could not render dashboard template");
            (
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                "Could not render dashboard",
            )
                .into_response()
        }
    }
}

async fn javascript() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../static/dashboard.js"),
    )
}

async fn stylesheet() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        include_str!("../static/dashboard.css"),
    )
}

async fn websocket(upgrade: WebSocketUpgrade, State(state): State<AppState>) -> impl IntoResponse {
    upgrade.on_upgrade(move |socket| {
        handle_websocket(socket, state.telemetry.subscribe(), state.controls)
    })
}

async fn handle_websocket(
    mut socket: WebSocket,
    mut telemetry: watch::Receiver<Option<Telemetry>>,
    controls: mpsc::Sender<ControlRequest>,
) {
    loop {
        tokio::select! {
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        if !handle_control_message(&mut socket, &controls, &text).await {
                            return;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return,
                    Some(Ok(Message::Ping(_))) | Some(Ok(Message::Pong(_))) => {}
                    Some(Ok(Message::Binary(_))) => {
                        if !send_control_result(
                            &mut socket,
                            None,
                            0.0,
                            Err("Binary WebSocket messages are not supported".into()),
                        )
                        .await
                        {
                            return;
                        }
                    }
                }
            }
            changed = telemetry.changed() => {
                if changed.is_err() {
                    return;
                }
                let sample = { telemetry.borrow_and_update().clone() };
                if let Some(sample) = sample {
                    let Ok(message) = serde_json::to_string(&sample) else {
                        error!("Could not serialize telemetry sample");
                        return;
                    };
                    if socket.send(Message::Text(message.into())).await.is_err() {
                        return;
                    }
                }
            }
        }
    }
}

async fn handle_control_message(
    socket: &mut WebSocket,
    controls: &mpsc::Sender<ControlRequest>,
    text: &str,
) -> bool {
    let command = match serde_json::from_str::<ClientMessage>(text) {
        Ok(ClientMessage::SetControl { axis, value }) => ControlCommand { axis, value },
        Err(error) => {
            warn!(%error, "Ignoring malformed dashboard control message");
            return send_control_result(socket, None, 0.0, Err("Invalid control message".into()))
                .await;
        }
    };
    let command = match command.validate() {
        Ok(command) => command,
        Err(error) => {
            return send_control_result(socket, Some(command.axis), command.value, Err(error))
                .await;
        }
    };

    let (response_tx, response_rx) = oneshot::channel();
    match controls.try_send(ControlRequest {
        command,
        response: response_tx,
    }) {
        Ok(()) => {}
        Err(mpsc::error::TrySendError::Full(_)) => {
            return send_control_result(
                socket,
                Some(command.axis),
                command.value,
                Err("JSBSim control queue is busy; try again".into()),
            )
            .await;
        }
        Err(mpsc::error::TrySendError::Closed(_)) => {
            return send_control_result(
                socket,
                Some(command.axis),
                command.value,
                Err("JSBSim control worker stopped".into()),
            )
            .await;
        }
    }

    let result = response_rx
        .await
        .unwrap_or_else(|_| Err("JSBSim control worker stopped".into()));
    send_control_result(socket, Some(command.axis), command.value, result).await
}

async fn send_control_result(
    socket: &mut WebSocket,
    axis: Option<ControlAxis>,
    value: f64,
    result: Result<(), String>,
) -> bool {
    let (ok, error) = match result {
        Ok(()) => (true, None),
        Err(error) => (false, Some(error)),
    };
    let response = serde_json::json!({
        "type": "control_result",
        "axis": axis,
        "value": value,
        "ok": ok,
        "error": error,
    });
    match serde_json::to_string(&response) {
        Ok(message) => socket.send(Message::Text(message.into())).await.is_ok(),
        Err(error) => {
            error!(%error, "Could not serialize control response");
            false
        }
    }
}

fn control_worker(mut requests: mpsc::Receiver<ControlRequest>, address: SocketAddr) {
    let mut console: Option<Console> = None;
    while let Some(request) = requests.blocking_recv() {
        let result = match console.as_mut() {
            Some(connection) => {
                connection.set(request.command.axis.property(), request.command.value)
            }
            None => match Console::connect(address, CONTROL_IO_TIMEOUT) {
                Ok(mut connection) => {
                    let result =
                        connection.set(request.command.axis.property(), request.command.value);
                    if result.is_ok() {
                        console = Some(connection);
                    }
                    result
                }
                Err(error) => Err(error),
            },
        };

        if result.is_err() {
            console = None;
        }
        let _ = request
            .response
            .send(result.map_err(|error| error.to_string()));
    }

    if let Some(mut console) = console
        && let Err(error) = console.close()
    {
        warn!(%error, "Could not close JSBSim control connection");
    }
}

#[cfg(test)]
mod tests {
    use super::{ClientMessage, ControlAxis, ControlCommand, parse_telemetry};

    #[test]
    fn parses_jsbsim_fields_and_converts_speed_and_altitude() {
        let sample =
            parse_telemetry("42,12.5,100,8000,2,-1,180,0,0,0.25,-0.5,0,0,0,0,0,0,0,0,0,0").unwrap();

        assert_eq!(sample.time, 12.5);
        assert!((sample.airspeed - 30.48).abs() < 1e-10);
        assert!((sample.altitude - 2438.4).abs() < 1e-10);
        assert_eq!(sample.roll, 2.0);
        assert_eq!(sample.pitch, -1.0);
        assert_eq!(sample.heading, 180.0);
        assert_eq!(sample.roll_rate, 0.25);
        assert_eq!(sample.pitch_rate, -0.5);
    }

    #[test]
    fn rejects_packets_with_wrong_field_count_or_non_finite_values() {
        assert!(parse_telemetry("1,2,3").is_err());
        assert!(parse_telemetry("0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,NaN").is_err());
    }

    #[test]
    fn validates_control_commands_against_simulation_limits() {
        assert!(
            ControlCommand {
                axis: ControlAxis::Roll,
                value: 0.02,
            }
            .validate()
            .is_ok()
        );
        assert!(
            ControlCommand {
                axis: ControlAxis::Roll,
                value: 0.021,
            }
            .validate()
            .is_err()
        );
        assert!(
            ControlCommand {
                axis: ControlAxis::Throttle,
                value: 0.6,
            }
            .validate()
            .is_ok()
        );
        assert!(
            ControlCommand {
                axis: ControlAxis::Throttle,
                value: f64::NAN,
            }
            .validate()
            .is_err()
        );
    }

    #[test]
    fn accepts_typed_control_messages_and_rejects_unknown_fields() {
        assert!(
            serde_json::from_str::<ClientMessage>(
                r#"{"type":"set_control","axis":"pitch","value":0.01}"#
            )
            .is_ok()
        );
        assert!(
            serde_json::from_str::<ClientMessage>(
                r#"{"type":"set_control","axis":"pitch","value":0.01,"property":"attitude/phi-deg"}"#
            )
            .is_err()
        );
        assert!(
            serde_json::from_str::<ClientMessage>(
                r#"{"type":"set_property","axis":"pitch","value":0.01}"#
            )
            .is_err()
        );
    }

    #[test]
    fn maps_flight_axes_to_jsbsim_control_properties() {
        assert_eq!(ControlAxis::Pitch.property(), "fcs/elevator-cmd-norm");
        assert_eq!(ControlAxis::Roll.property(), "fcs/aileron-cmd-norm");
        assert_eq!(ControlAxis::Yaw.property(), "fcs/rudder-cmd-norm");
        assert_eq!(ControlAxis::Throttle.property(), "fcs/throttle-cmd-norm");
    }
}
