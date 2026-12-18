use std::error::Error;
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::net::UdpSocket;
use std::collections::VecDeque;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use minifb::{Key, Window, WindowOptions};
use plotters::coord::Shift;
use plotters::{prelude::*};

// Conversion constant
const FT_TO_M: f64 = 0.3048;

// Number of seconds of telemetry to retain
const HISTORY_SECONDS: usize = 20;

// Expected telemetry frequency
const TELEMETRY_HZ: usize = 20;

// Maximum number of samples to retain
const MAX_SAMPLES: usize = HISTORY_SECONDS * TELEMETRY_HZ;

const WINDOW_WIDTH: usize = 1280;
const WINDOW_HEIGHT: usize = 800;

// Represents one live aircraft state.
#[derive(Clone, Copy)]
struct LiveTelemetry {
    time: f64,
    airspeed: f64,
    altitude: f64,

    roll: f64,
    pitch: f64,
    heading: f64,

    alpha: f64,
    beta: f64,

    roll_rate: f64,
    pitch_rate: f64,
    yaw_rate: f64,

    altitude_setpoint: f64,
    heading_setpoint: f64,
    altitude_hold: f64,
    heading_hold: f64,

    aileron_command: f64,
    elevator_command: f64,
    throttle_command: f64,

    elevator_position: f64,
    right_aileron_position: f64,

}

// Store rolling history of aircraft telemetry
struct TelemetryHistory {
    samples: VecDeque<LiveTelemetry>
}

impl TelemetryHistory {

    // Create an empty telemetry history
    fn new() -> Self {
        Self { 
            samples: VecDeque::with_capacity(MAX_SAMPLES) 
        }
    }

    // Add a new telemtry samples
    fn add(&mut self, telemetry: LiveTelemetry) {
        // Remove the oldest samples
        if self.samples.len() >=MAX_SAMPLES {
            self.samples.pop_front();
        }

        self.samples.push_back(telemetry);
    }

    // Clear history when simulation restarts
    fn clear(&mut self) {
        self.samples.clear();
    }
}



// Convert one incoming UDP packet into aircraft telemetry.
fn parse_packet(packet: &str) -> Result<LiveTelemetry, Box<dyn Error>> {

    let fields: Vec<&str> = packet.trim().split(',').collect();

    // We expect 21 values: one socket timestamp and 20 properties.
    if fields.len() != 21 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Expected 21 values, received {}", fields.len()),
        ).into());
    }

    // Convert each field into a floating-point number.
    let values: Vec<f64> = fields
        .iter()
        .map(|field| field.trim().parse::<f64>())
        .collect::<Result<Vec<f64>, _>>()?;

    let telemetry = LiveTelemetry {
        time: values[1],

        airspeed: values[2] * FT_TO_M,
        altitude: values[3] * FT_TO_M,

        roll: values[4],
        pitch: values[5],
        heading: values[6],

        alpha: values[7],
        beta: values[8],

        roll_rate: values[9],
        pitch_rate: values[10],
        yaw_rate: values[11],

        altitude_setpoint: values[12] * FT_TO_M,
        heading_setpoint: values[13],
        altitude_hold: values[14],
        heading_hold: values[15],

        aileron_command: values[16],
        elevator_command: values[17],
        throttle_command: values[18],

        elevator_position: values[19],
        right_aileron_position: values[20],

    };

    //println!("Received packet: {}", packet);

    Ok(telemetry)
}



// Graph Range Calculations
fn calculate_x_range(data: &[(f64, f64)]) -> (f64, f64) {
    if data.is_empty() {
        return (0.0, 20.0);
    }

    let first_time = data.first().unwrap().0;
    let last_time = data.last().unwrap().0;

    if last_time - first_time < 0.5 {
        return (first_time, first_time + 1.0);
    }

    (first_time, last_time)
}

fn calculate_y_range(data: &[(f64, f64)]) -> (f64, f64) {
    if data.is_empty() {
        return (-1.0, 1.0);
    }

    let min_value = data
        .iter()
        .map(|point| point.1)
        .fold(f64::INFINITY, f64::min);

    let max_value = data
        .iter()
        .map(|point| point.1)
        .fold(f64::NEG_INFINITY, f64::max);

    let range = max_value - min_value;

    let margin = (range * 0.1)
        .max(max_value.abs().max(min_value.abs())*0.05)
        .max(0.1);

    (min_value - margin, max_value + margin)
}


// Draw one graph
fn draw_panel(
    area: &DrawingArea<BitMapBackend<'_>, Shift>,
    title: &str,
    y_label: &str,
    data: &[(f64, f64)]
) -> Result<(), Box<dyn Error>> {
    let (x_min, x_max) = calculate_x_range(data);
    let (y_min, y_max) = calculate_y_range(data);

    let mut chart = ChartBuilder::on(area)
        .caption(title, ("sans-serif", 22))
        .margin(12)
        .x_label_area_size(35)
        .y_label_area_size(55)
        .build_cartesian_2d(x_min..x_max, y_min..y_max)?;

    chart
        .configure_mesh()
        .x_desc("Simulation time (s)")
        .y_desc(y_label)
        .draw()?;

    if !data.is_empty() {
        chart.draw_series(LineSeries::new(
            data.iter().copied(), 
            &BLUE,
        ))?;
    }

    Ok(())
}


// Draw all four graph panels.
fn draw_dashboard(
    root: &DrawingArea<BitMapBackend<'_>, Shift>,
    samples: &[LiveTelemetry],
) -> Result<(), Box<dyn Error>> {
    let roll_data: Vec<(f64, f64)> = samples
        .iter()
        .map(|s| (s.time, s.roll))
        .collect();

    let pitch_data: Vec<(f64, f64)> = samples
        .iter()
        .map(|s| (s.time, s.pitch))
        .collect();

    let roll_rate_data: Vec<(f64, f64)> = samples
        .iter()
        .map(|s| (s.time, s.roll_rate))
        .collect();

    let pitch_rate_data: Vec<(f64, f64)> = samples
        .iter()
        .map(|s| (s.time, s.pitch_rate))
        .collect();

    root.fill(&WHITE)?;

    let panels = root.split_evenly((2, 2));

    draw_panel(
        &panels[0], 
        "Roll Angle", 
        "Roll (degrees)", 
        &roll_data,
    )?;

    draw_panel(
        &panels[1], 
        "Pitch Angle", 
        "Pitch (degrees)", 
        &pitch_data,
    )?;

    draw_panel(
        &panels[2], 
        "Roll Rate", 
        "Roll rate (rad/s)", 
        &roll_rate_data,
    )?;

    draw_panel(
        &panels[3], 
        "Pitch Rate", 
        "Pitch rate (rad/s)", 
        &pitch_rate_data,
    )?;

    root.present()?;

    Ok(())
}





// Render all graphs
fn render_frame(
    history: &TelemetryHistory,
    window: &mut Window,
    pixels: &mut Vec<u32>,
) -> Result<(), Box<dyn Error>> {
    // Plotters draws into an RGB byte buffer
    let mut rgb_buffer = vec![0u8; WINDOW_WIDTH * WINDOW_HEIGHT * 3];

    {
        let backend = BitMapBackend::with_buffer(
            &mut rgb_buffer, 
            (WINDOW_WIDTH as u32, WINDOW_HEIGHT as u32),
        );

        let root = backend.into_drawing_area();
        
        let samples: Vec<LiveTelemetry> = history.samples.iter().copied().collect();

        draw_dashboard(&root, &samples)?;
    }

    // Convert Plotters' RGB pixels into u32 format expected by minifb
    pixels.clear();

    for pixel in rgb_buffer.chunks_exact(3) {
        let red = pixel[0] as u32;
        let green = pixel[1] as u32;
        let blue = pixel[2] as u32;

        let color = (red << 16) | (green << 8) | blue;

        pixels.push(color);
    }

    window.update_with_buffer(
        pixels, 
        WINDOW_WIDTH, 
        WINDOW_HEIGHT,
    )?;

    Ok(())


}

// Save the complete telemetry dataset as a csv file
// fn save_csv(
//     samples: &[LiveTelemetry],
//     filename: &str,
// ) -> Result<(), Box<dyn Error>> {
//     let file = File::create(filename)?;
//     let mut writer = BufWriter::new(file);

//     writeln!(
//         writer,
//         "time_s,airspeed_mps,altitude_m,roll_deg,pitch_deg,heading_deg,alpha_deg,beta_deg,roll_rate_rad_s,pitch_rate_rad_s,yaw_rate_rad_s"    
//     )?;

//     for s in samples {
//         writeln!(
//             writer,
//             "{:6},{:6},{:6},{:6},{:6},{:6},{:6},{:6},{:8},{:8},{:8}",
//             s.time,
//             s.airspeed,
//             s.altitude,
//             s.roll,
//             s.pitch,
//             s.heading,
//             s.alpha,
//             s.beta,
//             s.roll_rate,
//             s.pitch_rate,
//             s.yaw_rate,
//         )?;
//     }

//     writer.flush()?;

//     Ok(())
// }


// Save the final four-panel graph as a PNG.
fn save_final_plot(
    samples: &[LiveTelemetry],
    filename: &str,
) -> Result<(), Box<dyn Error>> {
    let backend = BitMapBackend::new(
        filename, 
        (WINDOW_WIDTH as u32, WINDOW_HEIGHT as u32),
    );

    let root = backend.into_drawing_area();

    draw_dashboard(&root, samples)?;

    println!("Final graph saved: {}", filename);

    Ok(())
}



// Main

fn main() -> Result<(), Box<dyn Error>> {

    // Register a font for plotters.
    match plotters::style::register_font(
        "sans-serif", 
        FontStyle::Normal,
        include_bytes!("../../assets/fonts/DejaVuSans.ttf"), 
    ) {
        Ok(_) => println!("Font registered successfully."),
        Err(_) => println!("Warning: Font registration failed"),
    }

    // Generate a unique timestamp for this run
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_secs();

    // Create output directories.
    fs::create_dir_all("logs")?;
    fs::create_dir_all("plots")?;

    let csv_filename = format!("logs/live_{}.csv", timestamp);
    let png_filename = format!("plots/live_{}.png", timestamp);

    // Open CSV file.
    let csv_file = File::create(&csv_filename)?;
    let mut csv_writer = BufWriter::new(csv_file);

    writeln!(
        csv_writer,
        "time_s,airspeed_mps,altitude_m,roll_deg,pitch_deg,heading_deg,alpha_deg,beta_deg,roll_rate_rad_s,pitch_rate_rad_s,yaw_rate_rad_s,altitude_setpoint_m,heading_setpoint,altitude_hold,heading_hold,aileron_cmd,elevator_cmd,throttle_cmd,elevator_pos,right_aileron_pos"
    )?;

    println!("CSV logging to: {}", csv_filename);



    // Open the graphical window
    let mut window = Window::new(
        "OpenWing - Live Flight Telemetry", 
        WINDOW_WIDTH, 
        WINDOW_HEIGHT, 
        WindowOptions::default(),
    )?;

    window.set_target_fps(20);

    // Listen for UDP packets from JSBSim.
    let socket = UdpSocket::bind("127.0.0.1:5501")?;

    // A timeout allows us to check whether the user closed the window even when
    // JSBSim is not sending packets
    socket.set_read_timeout(Some(Duration::from_millis(20 )))?;

    println!("========== OPENWING LIVE TELEMETRY ==========");
    println!("Listening on 127.0.0.1:5501");
    println!("Close the graph window or press ESC to exit. \n");

    let mut buffer = [0u8; 2048];

    let mut previous_time: Option<f64> = None;
    
    // create telemetry history
    let mut history = TelemetryHistory::new();

    // Complete dataset for CSV and final PNG
    let mut all_samples: Vec<LiveTelemetry> = Vec::new();

    let mut pixels = vec![0x32; WINDOW_WIDTH * WINDOW_HEIGHT];

    // Main telemetry and plotting loop.
    while window.is_open() && !window.is_key_down(Key::Escape) {
        let received = socket.recv_from(&mut buffer);

        match received {
            Ok((size, _source)) => {
                let message = String::from_utf8_lossy(&buffer[..size]);

                let telemetry = match parse_packet(&message) {
                    Ok(data) => data,
                    Err(error) => {
                        println!("Packet parsing error: {}", error);
                        continue;
                    }
                };

                // Detect simulation restarts.
                if let Some(previous) = previous_time {
                    if telemetry.time < previous {
                        println!("\n*** SIMULATION RESET DETECTED ***\n");
                        history.clear();

                        // Start a new graph segment after the simulation reset.
                        all_samples.clear();
                    }
                }

                previous_time = Some(telemetry.time);

                // Write this sample to CSV
                writeln!(
                    csv_writer,
                    "{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.8},{:.8},{:.8},{:.6},{:.6},{:.0},{:.0},{:.6},{:.6},{:.6},{:.6},{:.6}",
                    telemetry.time,
                    telemetry.airspeed,
                    telemetry.altitude,
                    telemetry.roll,
                    telemetry.pitch,
                    telemetry.heading,
                    telemetry.alpha,
                    telemetry.beta,
                    telemetry.roll_rate,
                    telemetry.pitch_rate,
                    telemetry.yaw_rate,
                    telemetry.altitude_setpoint,
                    telemetry.heading_setpoint,
                    telemetry.altitude_hold,
                    telemetry.heading_hold,
                    telemetry.aileron_command,
                    telemetry.elevator_command,
                    telemetry.throttle_command,
                    telemetry.elevator_position,
                    telemetry.right_aileron_position,
                )?;

                // Keep the CSV data safe even if the program is interrupted.
                csv_writer.flush()?;

                // Store the sample.
                history.add(telemetry);
                all_samples.push(telemetry);

                // Print aircraft state
                println!("TIME: {:.2} s", telemetry.time);

                println!(
                    "Airspeed: {:.2} m/s | Altitude: {:.2} m",
                    telemetry.airspeed,
                    telemetry.altitude,
                );

                println!(
                    "Roll: {:.3} deg | Pitch: {:.3} deg | Heading: {:.3} deg",
                    telemetry.roll,
                    telemetry.pitch,
                    telemetry.heading,
                );

                println!(
                    "AoA: {:.3} deg | Sideslip: {:.3} deg",
                    telemetry.alpha,
                    telemetry.beta,
                );

                println!(
                    "Roll rate: {:.4} rad/s | Pitch rate: {:.4} rad/s | Yaw rate: {:.4} rad/s",
                    telemetry.roll_rate,
                    telemetry.pitch_rate,
                    telemetry.yaw_rate,
                );

                println!(
                    "Heading setpoint: {:.2} deg | Altitude hold: {} | Heading hold: {}",
                    telemetry.heading_setpoint,
                    telemetry.altitude_hold,
                    telemetry.heading_hold,
                );

                println!(
                    "Commands — Aileron: {:.3} | Elevator: {:.3} | Throttle: {:.3}",
                    telemetry.aileron_command,
                    telemetry.elevator_command,
                    telemetry.throttle_command,
                );

                println!(
                    "Surface positions — Elevator: {:.4} rad | Right aileron: {:.4} rad",
                    telemetry.elevator_position,
                    telemetry.right_aileron_position,
                );


                println!(
                    "Stored samples: {}/{}",
                    history.samples.len(),
                    MAX_SAMPLES,
                );

                println!(" --------------------------------------------------------------------------- ");

                // Update all four graphs
                render_frame(&history, &mut window, &mut pixels)?;
            }

            // No packet arrived during this timeout. Continue checking window events

            Err(error)
                if error.kind() == io::ErrorKind::WouldBlock || error.kind() == io::ErrorKind::TimedOut =>
            {
                window.update();
            }

            // Any other socket error should stop program.
            Err(error) => return Err(error.into()),
        }
    }
    println!("OpenWing telemetry viewer closed.");

    // Flush the remaining CSV data.
    csv_writer.flush()?;

    println!("CSV saved: {}", csv_filename);

    // Save final graph
    save_final_plot(&all_samples, &png_filename)?;

    println!("\n=============================== RUN SAVED SUCCESSFULLY ===============================");

    Ok(())

}