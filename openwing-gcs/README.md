# OpenWing GCS

The first GCS milestone is a read-only browser dashboard. This process owns
the JSBSim UDP telemetry socket, keeps the latest aircraft sample, and sends
updates to connected browsers over a WebSocket.

## Run

From this directory:

```bash
cargo run
```

Open <http://127.0.0.1:3000>. Start JSBSim with its output directed to UDP
port `5501`. The GCS listens on `0.0.0.0:5501` by default, so it accepts
telemetry sent to the local machine. Do not run another receiver on that port
at the same time.

To select other bind addresses:

```bash
OW_UDP_BIND=0.0.0.0:5501 OW_HTTP_BIND=127.0.0.1:3000 cargo run
```

`OW_UDP_BIND` is the single UDP socket that receives the stream. `OW_HTTP_BIND`
controls the browser server; use `0.0.0.0:3000` only when you want to open the
dashboard from another machine.

## Telemetry fields

The receiver expects the JSBSim comma-separated packet: a leading socket
timestamp followed by the 20 numeric properties in the order configured by
`config/live_output.xml` in the OpenWing workspace. Airspeed
(`velocities/vtrue-fps`) and altitude (`position/h-sl-ft`) are converted from
feet to metres. Attitude values are in degrees and the roll-rate graph uses
`velocities/p-rad_sec` in radians per second. Malformed packets are logged and
ignored. A telemetry connection is marked live only while samples continue to
arrive; the dashboard separately reports a disconnected browser WebSocket.

Chart.js is loaded from jsDelivr, so the graphs require an internet connection.

## Milestone 2: JSBSim command-channel probe

The C172 aircraft configuration includes a JSBSim TCP input console on port
`1137`. This Rust CLI connects locally and uses JSBSim's `get` and `set`
commands. A `set` is read back and checked before the CLI reports success.
It is a development probe, not a flight controller or dashboard control.

While JSBSim and the GCS are running, query a harmless property:

```bash
cargo run --bin jsbsim_command -- get simulation/sim-time-sec
```

In the simulation only, a small normalized aileron test can be made and then
returned to neutral:

```bash
cargo run --bin jsbsim_command -- set fcs/aileron-cmd-norm 0.02
cargo run --bin jsbsim_command -- set fcs/aileron-cmd-norm 0
```

The normalized command range is `-1` to `1`; keep this probe small. The C172
autopilot also contributes to the aileron command, so this test does not
disable or replace the autopilot. The TCP input console has no authentication
and JSBSim binds it on all interfaces in this build. The Rust probe connects
only to `127.0.0.1`; do not expose port `1137` to an untrusted network.
