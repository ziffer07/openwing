# Milestone 3: First PProp roll-angle controller

## Purpose and current status

Milestone 3 is the first closed-loop control experiment: Rust reads the
simulated bank angle and commands the aileron in an attempt to hold a target
roll angle. The current implementation is a standalone Rust command-line
program. It is not a control feature in the browser GCS and is not suitable
for controlling a real aircraft.

The test aircraft is OpenWing's PProp model. Its aerodynamic and propulsion
parameters are preliminary estimates. JSBSim identifies it as an ALPHA model
for development only; results demonstrate the software/data path, not
validated aircraft behavior.

## What was added or changed

### PProp TCP command input

The PProp aircraft config now includes:

```xml
<input port="1139"/>
```

This makes JSBSim's TCP command console available for the PProp simulation.
Rust uses it to read numeric properties and set `fcs/aileron-cmd-norm`.
PProp uses port 1139 so it does not share C172's configured command port 1137.
The console is unauthenticated, so the Rust programs connect to loopback and
the port must not be exposed to an untrusted network.

The changed aircraft definition is
[PProp.xml](./simulation/pprop/aircraft/PProp/PProp.xml).

### PProp UDP telemetry output

[pprop_live_output.xml](./config/pprop_live_output.xml) sends PProp telemetry
to UDP port 5501 at 20 Hz. It lists 20 real PProp properties in order. JSBSim
adds its leading socket timestamp, giving the GCS the 21-value packet shape it
expects. The first 11 properties provide simulation time, speed, altitude,
attitude, aerodynamic angles, and body rates; the remaining properties are
control commands and surface positions.

This is a PProp-specific file. The existing
[live_output.xml](./config/live_output.xml) for the C172 was left unchanged.
Only one process should receive UDP port 5501 at a time; when the GCS is
running, it owns that socket.

### Shared Rust JSBSim console client

[lib.rs](./openwing-gcs/src/lib.rs) exports the
[jsbsim_console module](./openwing-gcs/src/jsbsim_console.rs), which is shared
by the one-shot property tool and the roll controller.

`Console::connect` opens a TCP connection, applies read/write timeouts, and
checks the JSBSim greeting. `Console::get` sends `get <property>`, waits for
the JSBSim prompt, and validates the returned property and finite numeric
value. `Console::set` sends `set <property> <value>` and checks the success
response. `Console::close` sends `quit` so JSBSim can close the session
cleanly. The same TCP connection is reused throughout a controller run rather
than opening a new connection for every sample.

The existing
[jsbsim_command.rs](./openwing-gcs/src/bin/jsbsim_command.rs) was updated to
use this shared client. Its `get` and `set` modes remain available for
individual property checks; `set` reads the value back and verifies it.

### Roll PID command-line program

[roll_pid.rs](./openwing-gcs/src/bin/roll_pid.rs) is the controller.
It accepts a target roll angle in degrees and a run duration in seconds.
It only accepts targets between -15 and 15 degrees and durations up to 50
seconds. The current PProp script runs for 60 seconds, leaving time for
startup and shutdown.

The controller reads:

- `attitude/phi-deg`: roll/bank angle in degrees.
- `velocities/p-rad_sec`: body roll rate in radians per second.

It writes:

- `fcs/aileron-cmd-norm`: normalized aileron command.

The loop aims for a 100 ms period (about 10 Hz), independently of JSBSim's
approximately 120 Hz integration step and the 20 Hz telemetry output. It
measures elapsed wall time between samples for the integral term and clamps
the calculated `dt` to 0.01-0.5 seconds.

## PID concept and sign convention

The roll error is:

```text
error = target_roll - measured_roll
```

In the PProp model, small step tests showed that a positive normalized
aileron command initially drives roll in the negative direction. Therefore
the controller's sign is inverted from a generic positive-gain controller:

```text
command = -Kp * error
          -Ki * integral(error * dt)
          +Kd * roll_rate
```

The code converts measured roll rate from radians per second to degrees per
second before applying the derivative/damping gain. Near wings-level flight,
body roll rate `p` is a useful approximation of the rate of change of bank
angle. The rate term opposes ongoing roll motion so the controller is less
likely to overshoot. This approximation becomes less exact at larger pitch
and bank angles.

The initial, deliberately small gains are:

```text
Kp = 0.0008
Ki = 0.00005
Kd = 0.0015
```

These are initial simulation values, not gains derived from validated
aircraft data. The normalized aileron output is clamped to +/-0.02, and the
integral is clamped to +/-20 degree-seconds. Conditional integration avoids
adding more integral error when the command is saturated and the current
error would drive it further into saturation. These bounds limit this test;
they do not make the model or controller safe for real aircraft.

## How to run

Start each program in its own terminal, from the OpenWing monorepo and the
separate JSBSim checkout.

Terminal 1: start the GCS, which owns UDP port 5501:

```bash
cd ~/rc-projects/openwing/openwing-gcs
cargo run
```

Terminal 2: start the PProp simulation and its telemetry output:

```bash
cd ~/rc-projects/jsbsim
./build/src/JSBSim \
  --root=/home/aryan/rc-projects/openwing/simulation/pprop \
  --script=/home/aryan/rc-projects/openwing/simulation/scripts/PProp_cruise.xml \
  --logdirectivefile=/home/aryan/rc-projects/openwing/config/pprop_live_output.xml \
  --realtime
```

Terminal 3: choose the PProp command port and run a 10-degree, 20-second
experiment:

```bash
cd ~/rc-projects/openwing/openwing-gcs
export OW_JSBSIM_COMMAND_ADDR=127.0.0.1:1139
cargo run --bin roll_pid -- 10 20
```

The controller prints roll, roll rate, and aileron command approximately once
per second. When its duration expires or it receives Ctrl-C, it attempts to
set the aileron command to zero and close the JSBSim connection. The simulator
must still be running for those commands to succeed. If JSBSim has exited or
the TCP connection has failed, the controller reports the cleanup error; it
cannot change a property in a stopped simulator.

The GCS remains read-only. Its dashboard can show the resulting aircraft
telemetry while the separate controller process sends commands.

## Development and test notes

### Confirming the command direction

Before adding feedback, small manual steps were sent to PProp:

- With `fcs/aileron-cmd-norm` set to `+0.02`, the observed roll rate was
  negative (for example, about -0.056 rad/s shortly after the step).
- With the command set to `-0.02`, the observed roll rate was positive (for
  example, about +0.087 rad/s shortly after the step).
- `fcs/right-aileron-pos-rad` also changed from neutral; one readback was
  approximately -0.00866 rad for the positive command.

These observations established the sign used by this PProp controller. They
are samples from this approximate model and are not universal aileron
conventions.

### Closed-loop trial

In the 10-degree test, the controller trace began with roll already near
10.7-10.9 degrees and ended near 10.3-10.4 degrees after 10-20 seconds. The
command was around 0.001 normalized and returned to zero on completion. A
Ctrl-C test also produced the neutralization message.

This was a **near-target hold test**, not a demonstrated capture from
wings-level. With neutral aileron, the unvalidated PProp simulation itself
drifts toward roughly 11 degrees of roll over the run. The controller's small
correction held the observed state near the chosen target, but more controlled
trials are required to quantify the controller's contribution and stability.

### Problems encountered and changes made

1. **The PProp TCP console was not enabled.** PProp initially had no
   `<input>` directive, so JSBSim would not open a command listener for it.
   Adding the input directive enabled the command channel.
2. **Port 1137 was not a good shared choice.** A later JSBSim restart reported
   bind error 98 ("address already in use") on 1137. The exact owner was not
   conclusively identified after the failure. Since C172 also uses 1137,
   PProp was assigned its own port, 1139; the Rust client then selected it
   using `OW_JSBSIM_COMMAND_ADDR`.
3. **Starting JSBSim before the GCS caused an initial UDP send error.** The
   first simultaneous startup logged "Connection refused" for UDP output
   before the receiver was ready. Starting the GCS first, confirming it was
   listening, and then starting JSBSim allowed telemetry to reach the
   dashboard.
4. **The TCP client needed clean shutdown.** JSBSim's input console expects
   line-terminated commands and a `quit` command to close a client cleanly.
   The shared client now reads through the JSBSim prompt and sends `quit` at
   the end of one-shot commands and controller runs.
5. **The first controller build had an error-type mismatch across Tokio's
   blocking task boundary.** The worker returns a `Send + Sync` error type;
   the Tokio join error is converted separately to an I/O error. This made
   both error paths explicit and allowed the Ctrl-C handler to signal the
   worker to perform neutralization.
6. **A `--help` probe printed usage as an error.** The small CLI currently
   accepts positional target and duration arguments and does not implement a
   `--help` option. Use the documented command format instead.

Formatting and all Rust tests passed after these changes: two console parsing
tests, one CLI finite-value test, two GCS telemetry parsing tests, and three
PID logic tests.

## What remains

- Repeat from a known initial roll angle and quantify error, overshoot,
  settling time, and steady-state rate.
- Compare commanded trials with a neutral-control baseline; do not infer
  controller performance just from the near-target run above.
- Investigate and correct the PProp model's neutral-roll drift before treating
  the model as a useful predictor. Its aerodynamic, mass, and propulsion data
  still need validation.
- Revisit gains and limits only after the model and test conditions are better
  characterized.
- Keep the controller standalone for now. GCS control UI, autopilot mode
  management, heading/altitude/airspeed control, and waypoint guidance are
  later work.
