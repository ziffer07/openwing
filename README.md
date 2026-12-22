# OpenWing

Open-source fixed-wing flight-control and ground-control project.

## Projects

- `telemetry/`: Rust telemetry tools
- `openwing-gcs/`: browser-based ground-control dashboard
- `config/`: JSBSim telemetry output configuration

JSBSim is built separately; see the project setup instructions before running the simulation.

## PProp simulation

The PProp aircraft and engine definitions are first-pass models with
unvalidated aerodynamic and propulsion estimates. Treat them as simulation
development assets, not validated predictions of the physical aircraft.

Start the browser GCS in one terminal:

```bash
cd ~/rc-projects/openwing/openwing-gcs
cargo run
```

Start PProp in a second terminal from the JSBSim checkout. The PProp model
opens its local TCP command console on port `1139` and sends telemetry to the
GCS over UDP port `5501`:

```bash
cd ~/rc-projects/jsbsim
./build/src/JSBSim \
  --root=/home/aryan/rc-projects/openwing/simulation/pprop \
  --script=/home/aryan/rc-projects/openwing/simulation/scripts/PProp_cruise.xml \
  --logdirectivefile=/home/aryan/rc-projects/openwing/config/pprop_live_output.xml \
  --realtime
```

The run lasts 60 simulation seconds. While it is running, the Rust command
probe can inspect or set simulation properties from a third terminal:

```bash
cd ~/rc-projects/openwing/openwing-gcs
export OW_JSBSIM_COMMAND_ADDR=127.0.0.1:1139
cargo run --bin jsbsim_command -- get attitude/phi-deg
cargo run --bin jsbsim_command -- set fcs/aileron-cmd-norm 0.02
cargo run --bin jsbsim_command -- set fcs/aileron-cmd-norm 0
```

For the first bounded roll-angle controller experiment, command a 10-degree
bank for 20 seconds:

```bash
export OW_JSBSIM_COMMAND_ADDR=127.0.0.1:1139
cargo run --bin roll_pid -- 10 20
```

The controller is an early simulation-only experiment, limits its normalized
aileron output to `±0.02`, and returns the command to zero when it completes
or receives Ctrl-C. It uses PProp's measured body roll rate for damping and
the current model's tested aileron direction. The gains are initial values,
not validated tuning. Review the printed roll and command trace; do not treat
this as a validated flight controller.

For the implementation details, test history, and study notes, see
[milestone_three.md](./milestone_three.md).

The command console is unauthenticated. The Rust probe connects to
`127.0.0.1`; do not expose TCP port `1139` to an untrusted network. Only one
process should receive UDP port `5501` at a time.

The GCS dashboard also includes simulation-only pitch, roll, yaw, and throttle
sliders. The surface commands are capped at `±0.02` and throttle at `0.60`.
They require the running JSBSim command console and do not start or stop the
simulation; lift is produced by airspeed and attitude. Keep the dashboard
bound to localhost because its controls, like the JSBSim command console, are
unauthenticated.
