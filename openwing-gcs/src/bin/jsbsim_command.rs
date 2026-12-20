use std::{env, error::Error, io, net::SocketAddr, time::Duration};

use openwing_gcs::jsbsim_console::Console;

const DEFAULT_ADDRESS: &str = "127.0.0.1:1137";
const IO_TIMEOUT: Duration = Duration::from_secs(3);

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = env::args().skip(1).collect();
    let address = command_address()?;

    match args.as_slice() {
        [operation, property] if operation == "get" => {
            let mut console = Console::connect(address, IO_TIMEOUT)?;
            let operation = console.get(property);
            let close = console.close();
            let value = finish_with_close(operation, close)?;
            println!("{property} = {value}");
        }
        [operation, property, value] if operation == "set" => {
            let value = parse_finite(value)?;
            let mut console = Console::connect(address, IO_TIMEOUT)?;
            let operation = console.set(property, value).and_then(|()| {
                let actual = console.get(property)?;
                if (actual - value).abs() > 0.00001 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("JSBSim read back {actual}, expected {value}"),
                    ));
                }
                Ok(actual)
            });
            let close = console.close();
            let actual = finish_with_close(operation, close)?;
            println!("{property} verified at {actual}");
        }
        _ => {
            eprintln!(
                "Usage:\n  cargo run --bin jsbsim_command -- get <property>\n  \
                 cargo run --bin jsbsim_command -- set <property> <number>\n\
                 Optional address override: OW_JSBSIM_COMMAND_ADDR=127.0.0.1:1137"
            );
            std::process::exit(2);
        }
    }

    Ok(())
}

fn command_address() -> Result<SocketAddr, Box<dyn Error>> {
    Ok(env::var("OW_JSBSIM_COMMAND_ADDR")
        .unwrap_or_else(|_| DEFAULT_ADDRESS.into())
        .parse()?)
}

fn parse_finite(value: &str) -> Result<f64, Box<dyn Error>> {
    let value = value.parse::<f64>()?;
    if !value.is_finite() {
        return Err("Value must be finite".into());
    }
    Ok(value)
}

fn finish_with_close<T>(
    operation: io::Result<T>,
    close: io::Result<()>,
) -> Result<T, Box<dyn Error>> {
    match (operation, close) {
        (Ok(value), Ok(())) => Ok(value),
        (Err(error), Ok(())) => Err(error.into()),
        (Ok(_), Err(error)) => Err(error.into()),
        (Err(operation_error), Err(close_error)) => Err(format!(
            "{operation_error}; additionally, closing the JSBSim connection failed: {close_error}"
        )
        .into()),
    }
}

#[cfg(test)]
mod tests {
    use super::parse_finite;

    #[test]
    fn rejects_non_finite_property_values() {
        assert!(parse_finite("0.02").is_ok());
        assert!(parse_finite("NaN").is_err());
    }
}
