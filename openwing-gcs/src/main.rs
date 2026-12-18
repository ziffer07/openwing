use std::{error::Error, net::SocketAddr};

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
use serde::Serialize;
use tokio::{
    net::{TcpListener, UdpSocket},
    sync::watch,
};
use tracing::{error, warn};

const TELEMETRY_FIELDS: usize = 21;
const FEET_TO_METRES: f64 = 0.3048;
const FEET_PER_SECOND_TO_METRES_PER_SECOND: f64 = 0.3048;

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
}

#[derive(Template)]
#[template(path = "dashboard.html")]
struct DashboardTemplate;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    tracing_subscriber::fmt::init();

    let udp_address = address_from_env("OW_UDP_BIND", "0.0.0.0:5501")?;
    let http_address = address_from_env("OW_HTTP_BIND", "127.0.0.1:3000")?;
    let udp_socket = UdpSocket::bind(udp_address).await?;
    let http_listener = TcpListener::bind(http_address).await?;
    let (telemetry_tx, _) = watch::channel(None);

    let state = AppState {
        telemetry: telemetry_tx.clone(),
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
    upgrade.on_upgrade(move |socket| handle_websocket(socket, state.telemetry.subscribe()))
}

async fn handle_websocket(
    mut socket: WebSocket,
    mut telemetry: watch::Receiver<Option<Telemetry>>,
) {
    loop {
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

        if telemetry.changed().await.is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::parse_telemetry;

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
}
