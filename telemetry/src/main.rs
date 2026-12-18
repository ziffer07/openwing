use std::env;
use std::error::Error;
use std::io;

use csv::StringRecord;
use plotters::prelude::*;

// Conversion constants
const FT_TO_M: f64 = 0.3048;
const DEG_TO_RAD: f64 = std::f64::consts::PI / 180.0;

// Represents the state of the aircraft at one instant.
struct Telemetry {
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
}

// Find a CSV column by its header name.
fn column_index(
    headers: &StringRecord,
    name: &str,
) -> Result<usize, Box<dyn Error>> {

    headers
        .iter()
        .position(|header| header == name)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("Column not found: {}", name),
            )
            .into()
        })
}

// Extract a numerical value from a CSV record.
fn read_value(
    record: &StringRecord,
    index: usize,
) -> Result<f64, Box<dyn Error>> {

    let value = record.get(index).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "Missing CSV value",
        )
    })?;

    Ok(value.trim().parse::<f64>()?)
}

// Generate line graph from one telemetry parameter
fn plot_telemetry<F>(
    samples: &[Telemetry],
    filename: &str,
    title: &str,
    y_label: &str,
    value: F,
) -> Result<(), Box<dyn Error>> 
where F: Fn(&Telemetry) -> f64,
{
    // Get time range
    let first_time = samples.first().unwrap().time;
    let last_time = samples.last().unwrap().time;

    // Get the minimum and maximum value for selected parameter
    let min_value = samples
        .iter()
        .map(|s| value(s))
        .fold(f64::INFINITY, f64::min);

    let max_value = samples
        .iter()
        .map(|s| value(s))
        .fold(f64::NEG_INFINITY, f64::max);

    // Adding some padding so the graph doesn't touch the edges
    let padding = ((max_value - min_value) * 0.1).max(0.1);

    let y_min = min_value - padding;
    let y_max = max_value + padding;

    // Avoid an invalid time range if there is only one timestamp
    let (x_min, x_max) = if first_time == last_time {
        (first_time - 0.5, last_time + 0.5)
    } else {
        (first_time, last_time)
    };

    // Create the PNG drawing area
    let root = BitMapBackend::new(filename, (1280, 720)).into_drawing_area();

    root.fill(&WHITE)?;

    // Build the chart
    let mut chart = ChartBuilder::on(&root)
        .caption(title, ("sans-serif", 30))
        .margin(20)
        .x_label_area_size(50)
        .y_label_area_size(70)
        .build_cartesian_2d(x_min..x_max, y_min..y_max)?;

    // Add axis labels and grids
    chart
        .configure_mesh()
        .x_desc("Time (seconds)")
        .y_desc(y_label)
        .draw()?;

    // Draw the telemetry line
    chart.draw_series(LineSeries::new(
        samples.iter().map(|s| (s.time, value(s))), 
        &BLUE
    ))?;

    // Save the PNG
    root.present()?;
    println!("Generated: {}", filename);

    Ok(())

}

fn main() -> Result<(), Box<dyn Error>> {

    let args: Vec<String> = env::args().collect();

    if args.len() < 2 {
        println!("Usage: cargo run -- <csv_file>");
        return Ok(());
    }

    match plotters::style::register_font(
        "sans-serif",
        FontStyle::Normal,
        include_bytes!("../assets/fonts/DejaVuSans.ttf"),
    ) {
        Ok(_) => println!("Font registered successfully."),
        Err(_) => println!("Warning: Font registration failed."),
    }

    let filename = &args[1];

    let mut reader = csv::Reader::from_path(filename)?;

    let headers = reader.headers()?.clone();

    // Identify the columns we need.
    let time_col = column_index(&headers, "Time")?;
    let speed_col = column_index(&headers, "V_{Total} (ft/s)")?;
    let altitude_col = column_index(&headers, "Altitude ASL (ft)")?;

    let roll_col = column_index(&headers, "Phi (deg)")?;
    let pitch_col = column_index(&headers, "Theta (deg)")?;
    let heading_col = column_index(&headers, "Psi (deg)")?;

    let alpha_col = column_index(&headers, "Alpha (deg)")?;
    let beta_col = column_index(&headers, "Beta (deg)")?;

    let p_col = column_index(&headers, "P (deg/s)")?;
    let q_col = column_index(&headers, "Q (deg/s)")?;
    let r_col = column_index(&headers, "R (deg/s)")?;

    let mut samples: Vec<Telemetry> = Vec::new();

    // Process every simulation record.
    for result in reader.records() {

        let record = result?;

        let sample = Telemetry {
            time: read_value(&record, time_col)?,

            airspeed: read_value(&record, speed_col)? * FT_TO_M,

            altitude: read_value(&record, altitude_col)? * FT_TO_M,

            roll: read_value(&record, roll_col)?,
            pitch: read_value(&record, pitch_col)?,
            heading: read_value(&record, heading_col)?,

            alpha: read_value(&record, alpha_col)?,
            beta: read_value(&record, beta_col)?,

            roll_rate: read_value(&record, p_col)? * DEG_TO_RAD,
            pitch_rate: read_value(&record, q_col)? * DEG_TO_RAD,
            yaw_rate: read_value(&record, r_col)? * DEG_TO_RAD,
        };

        samples.push(sample);
    }

    if samples.is_empty() {
        println!("No telemetry records found.");
        return Ok(());
    }

    // First and last samples.
    let first = &samples[0];
    let last = samples.last().unwrap();

    // Calculate average airspeed.
    let average_speed: f64 =
        samples.iter().map(|s| s.airspeed).sum::<f64>()
        / samples.len() as f64;

    // Find minimum and maximum altitude.
    let min_altitude = samples
        .iter()
        .map(|s| s.altitude)
        .fold(f64::INFINITY, f64::min);

    let max_altitude = samples
        .iter()
        .map(|s| s.altitude)
        .fold(f64::NEG_INFINITY, f64::max);

    // Display results.
    println!("\n========== OPENWING TELEMETRY ==========");

    println!("\nSIMULATION");
    println!("Total records: {}", samples.len());
    println!("Duration: {:.2} seconds", last.time - first.time);

    println!("\nINITIAL AIRCRAFT STATE");
    println!("Airspeed: {:.2} m/s", first.airspeed);
    println!("Altitude: {:.2} m", first.altitude);
    println!("Roll: {:.2} degrees", first.roll);
    println!("Pitch: {:.2} degrees", first.pitch);
    println!("Heading: {:.2} degrees", first.heading);

    println!("\nFINAL AIRCRAFT STATE");
    println!("Time: {:.2} seconds", last.time);
    println!("Airspeed: {:.2} m/s", last.airspeed);
    println!("Altitude: {:.2} m", last.altitude);
    println!("Roll: {:.2} degrees", last.roll);
    println!("Pitch: {:.2} degrees", last.pitch);
    println!("Heading: {:.2} degrees", last.heading);

    println!("\nFLIGHT STATISTICS");
    println!("Average airspeed: {:.2} m/s", average_speed);
    println!("Minimum altitude: {:.2} m", min_altitude);
    println!("Maximum altitude: {:.2} m", max_altitude);

    println!("\nFINAL ANGULAR RATES");
    println!("Roll rate: {:.4} rad/s", last.roll_rate);
    println!("Pitch rate: {:.4} rad/s", last.pitch_rate);
    println!("Yaw rate: {:.4} rad/s", last.yaw_rate);

    println!("\nAERODYNAMIC PARAMETERS");
    println!("Angle of attack: {:.2} degrees", last.alpha);
    println!("Sideslip angle: {:.2} degrees", last.beta);

    println!("\n========================================");

    // Create a directory for the graphs.
    std::fs::create_dir_all("plots")?;

    // Generate telemetry graphs
    plot_telemetry(
        &samples, 
        "plots/airspeed.png",
        "Airspeed vs Time", 
        "Airspeed (m/s)", 
        |s| s.airspeed,
    )?;

    plot_telemetry(
        &samples,
        "plots/altitude.png",
        "Altitude vs Time",
        "Altitude (m)",
        |s| s.altitude,
    )?;

    plot_telemetry(
        &samples,
        "plots/roll.png",
        "Roll Angle vs Time",
        "Roll (degrees)",
        |s| s.roll,
    )?;

    plot_telemetry(
        &samples,
        "plots/pitch.png",
        "Pitch Angle vs Time",
        "Pitch (degrees)",
        |s| s.pitch,
    )?;

    plot_telemetry(
        &samples,
        "plots/angle_of_attack.png",
        "Angle of Attack vs Time",
        "Angle of attack (degrees)",
        |s| s.alpha,
    )?;

    Ok(())
}