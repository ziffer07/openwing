use std::{
    env,
    error::Error,
    io,
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use openwing_gcs::jsbsim_console::Console;

const DEFAULT_ADDRESS: &str = "127.0.0.1:1137";
const IO_TIMEOUT: Duration = Duration::from_secs(3);
const CONTROL_PERIOD: Duration = Duration::from_millis(100);
const ROLL_PROPERTY: &str = "attitude/phi-deg";
const ROLL_RATE_PROPERTY: &str = "velocities/p-rad_sec";
const AILERON_PROPERTY: &str = "fcs/aileron-cmd-norm";
const MAX_TARGET_DEG: f64 = 15.0;
const MAX_DURATION_SEC: f64 = 50.0;
const MAX_AILERON_COMMAND: f64 = 0.02;
const KP: f64 = 0.0008;
const KI: f64 = 0.00005;
const KD: f64 = 0.0015;
const MAX_INTEGRAL_DEG_SEC: f64 = 20.0;
const RAD_TO_DEG: f64 = 180.0 / std::f64::consts::PI;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error + Send + Sync>> {
    let (target_deg, duration) = parse_arguments()?;
    let address: SocketAddr = env::var("OW_JSBSIM_COMMAND_ADDR")
        .unwrap_or_else(|_| DEFAULT_ADDRESS.into())
        .parse()?;
    let cancelled = Arc::new(AtomicBool::new(false));
    let worker_cancelled = Arc::clone(&cancelled);

    let mut worker = tokio::task::spawn_blocking(move || {
        run_controller(address, target_deg, duration, worker_cancelled)
    });

    let result = tokio::select! {
        result = &mut worker => result.map_err(io::Error::other)?,
        signal = tokio::signal::ctrl_c() => {
            signal?;
            cancelled.store(true, Ordering::SeqCst);
            let result = worker.await.map_err(io::Error::other)?;
            println!("Ctrl-C received; aileron command returned to neutral.");
            result
        }
    };
    result?;

    Ok(())
}

fn parse_arguments() -> Result<(f64, Duration), Box<dyn Error + Send + Sync>> {
    let args: Vec<String> = env::args().skip(1).collect();
    let [target, duration] = args.as_slice() else {
        return Err("Usage: cargo run --bin roll_pid -- <target-roll-deg> <duration-sec>".into());
    };

    let target = target.parse::<f64>()?;
    if !target.is_finite() || target.abs() > MAX_TARGET_DEG {
        return Err(format!(
            "Target roll must be between -{MAX_TARGET_DEG} and {MAX_TARGET_DEG} degrees"
        )
        .into());
    }

    let duration = duration.parse::<f64>()?;
    if !duration.is_finite() || duration <= 0.0 || duration > MAX_DURATION_SEC {
        return Err(format!(
            "Duration must be greater than 0 and no more than {MAX_DURATION_SEC} seconds"
        )
        .into());
    }

    Ok((target, Duration::from_secs_f64(duration)))
}

fn run_controller(
    address: SocketAddr,
    target_deg: f64,
    duration: Duration,
    cancelled: Arc<AtomicBool>,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let mut console = Console::connect(address, IO_TIMEOUT)?;
    let run_result = run_control_loop(&mut console, target_deg, duration, &cancelled);
    let neutral_result = console.set(AILERON_PROPERTY, 0.0);
    let close_result = console.close();

    finish_control_run(run_result, neutral_result, close_result)?;
    Ok(())
}

fn run_control_loop(
    console: &mut Console,
    target_deg: f64,
    duration: Duration,
    cancelled: &AtomicBool,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let started = Instant::now();
    let mut previous_sample = None;
    let mut last_report = Duration::ZERO;
    let mut pid = RollPid::default();

    println!(
        "PProp roll PID: target={target_deg:.1} deg, duration={:.1} s, aileron limit=±{MAX_AILERON_COMMAND:.3}",
        duration.as_secs_f64()
    );

    while started.elapsed() < duration && !cancelled.load(Ordering::SeqCst) {
        let cycle_started = Instant::now();
        let roll_deg = console.get(ROLL_PROPERTY)?;
        let roll_rate_rad_sec = console.get(ROLL_RATE_PROPERTY)?;
        let sample_time = Instant::now();
        let dt = previous_sample
            .map(|previous: Instant| sample_time.duration_since(previous).as_secs_f64())
            .unwrap_or(CONTROL_PERIOD.as_secs_f64())
            .clamp(0.01, 0.5);

        let aileron_command = pid.update(target_deg, roll_deg, roll_rate_rad_sec, dt);
        console.set(AILERON_PROPERTY, aileron_command)?;

        let elapsed = started.elapsed();
        if elapsed - last_report >= Duration::from_secs(1) {
            println!(
                "t={:.1}s roll={:.2} deg rate={:.2} deg/s aileron={:.4}",
                elapsed.as_secs_f64(),
                roll_deg,
                roll_rate_rad_sec * RAD_TO_DEG,
                aileron_command
            );
            last_report = elapsed;
        }
        previous_sample = Some(sample_time);

        if let Some(wait) = CONTROL_PERIOD.checked_sub(cycle_started.elapsed()) {
            thread::sleep(wait);
        }
    }

    Ok(())
}

#[derive(Default)]
struct RollPid {
    integral_error_deg_sec: f64,
}

impl RollPid {
    fn update(&mut self, target_deg: f64, roll_deg: f64, roll_rate_rad_sec: f64, dt: f64) -> f64 {
        let error_deg = target_deg - roll_deg;
        let proposed_integral = (self.integral_error_deg_sec + error_deg * dt)
            .clamp(-MAX_INTEGRAL_DEG_SEC, MAX_INTEGRAL_DEG_SEC);
        let roll_rate_deg_sec = roll_rate_rad_sec * RAD_TO_DEG;
        let proposed_command = -KP * error_deg - KI * proposed_integral + KD * roll_rate_deg_sec;
        let pushes_further_into_saturation = (proposed_command > MAX_AILERON_COMMAND
            && error_deg < 0.0)
            || (proposed_command < -MAX_AILERON_COMMAND && error_deg > 0.0);

        if !pushes_further_into_saturation {
            self.integral_error_deg_sec = proposed_integral;
        }

        let command = -KP * error_deg - KI * self.integral_error_deg_sec + KD * roll_rate_deg_sec;
        command.clamp(-MAX_AILERON_COMMAND, MAX_AILERON_COMMAND)
    }
}

fn finish_control_run(
    run: Result<(), Box<dyn Error + Send + Sync>>,
    neutral: io::Result<()>,
    close: io::Result<()>,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let mut errors = Vec::new();
    if let Err(error) = run {
        errors.push(format!("controller failed: {error}"));
    }
    if let Err(error) = neutral {
        errors.push(format!("could not set aileron command to neutral: {error}"));
    }
    if let Err(error) = close {
        errors.push(format!(
            "could not close JSBSim connection cleanly: {error}"
        ));
    }

    if errors.is_empty() {
        println!("Controller stopped; aileron command returned to neutral.");
        Ok(())
    } else {
        Err(errors.join("; ").into())
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_AILERON_COMMAND, RollPid};

    #[test]
    fn commands_toward_positive_roll_using_verified_pprop_sign() {
        let mut controller = RollPid::default();
        let command = controller.update(10.0, 0.0, 0.0, 0.1);
        assert!(command < 0.0);
    }

    #[test]
    fn roll_rate_damping_reduces_the_command_into_the_turn() {
        let mut controller = RollPid::default();
        let stationary = controller.update(10.0, 5.0, 0.0, 0.1);
        let rolling_toward_target = controller.update(10.0, 5.0, 0.1, 0.1);
        assert!(rolling_toward_target > stationary);
    }

    #[test]
    fn command_and_integral_are_limited() {
        let mut controller = RollPid::default();
        for _ in 0..10_000 {
            let command = controller.update(15.0, -90.0, 10.0, 0.1);
            assert!(command.abs() <= MAX_AILERON_COMMAND);
        }
        assert!(controller.integral_error_deg_sec.abs() <= 20.0);
    }
}
