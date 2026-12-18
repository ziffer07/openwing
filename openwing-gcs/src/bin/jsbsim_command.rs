use std::{
    env,
    error::Error,
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    time::Duration,
};

const DEFAULT_ADDRESS: &str = "127.0.0.1:1137";
const PROMPT: &str = "JSBSim> ";
const IO_TIMEOUT: Duration = Duration::from_secs(3);

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = env::args().skip(1).collect();
    let address = env::var("OW_JSBSIM_COMMAND_ADDR").unwrap_or_else(|_| DEFAULT_ADDRESS.into());
    let address: SocketAddr = address.parse()?;

    match args.as_slice() {
        [operation, property] if operation == "get" => {
            validate_property(property)?;
            run_get(address, property)?;
        }
        [operation, property, value] if operation == "set" => {
            validate_property(property)?;
            run_set(address, property, parse_finite(value)?)?;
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

fn run_get(address: SocketAddr, property: &str) -> Result<(), Box<dyn Error>> {
    let mut connection = connect(address)?;
    let response = send_command(&mut connection, &format!("get {property}"));
    let response = finish_with_close(response, close_console(&mut connection))?;
    print_response(&response);
    Ok(())
}

fn run_set(address: SocketAddr, property: &str, value: f64) -> Result<(), Box<dyn Error>> {
    let mut connection = connect(address)?;
    let operation = (|| {
        let response = send_command(
            &mut connection,
            &format!("set {property} {}", format_number(value)),
        )?;
        if !response.contains("set successful") {
            return Err(format!("JSBSim rejected the set command: {}", response.trim()).into());
        }

        let response = send_command(&mut connection, &format!("get {property}"))?;
        let actual = parse_get_value(property, &response)?;
        if (actual - value).abs() > 0.00001 {
            return Err(format!(
                "JSBSim accepted the command but read-back was {actual}, expected {value}"
            )
            .into());
        }
        Ok(actual)
    })();

    let actual = finish_with_close(operation, close_console(&mut connection))?;
    println!("{property} verified at {actual}");
    Ok(())
}

fn connect(address: SocketAddr) -> Result<TcpStream, Box<dyn Error>> {
    let mut connection = TcpStream::connect_timeout(&address, IO_TIMEOUT)?;
    connection.set_read_timeout(Some(IO_TIMEOUT))?;
    connection.set_write_timeout(Some(IO_TIMEOUT))?;
    connection.set_nodelay(true)?;

    let greeting = read_until_prompt(&mut connection)?;
    if !greeting.starts_with("Connected to JSBSim server") {
        return Err(format!("Unexpected JSBSim greeting: {}", greeting.trim()).into());
    }

    Ok(connection)
}

fn send_command(connection: &mut TcpStream, command: &str) -> Result<String, Box<dyn Error>> {
    connection.write_all(command.as_bytes())?;
    connection.write_all(b"\r\n")?;
    Ok(read_until_prompt(connection)?)
}

fn close_console(connection: &mut TcpStream) -> io::Result<()> {
    connection.write_all(b"quit\r\n")?;

    let mut response = String::new();
    connection.read_to_string(&mut response)?;
    if !response.contains("Closing connection") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Unexpected JSBSim close response: {}", response.trim()),
        ));
    }

    Ok(())
}

fn finish_with_close<T>(
    operation: Result<T, Box<dyn Error>>,
    close: io::Result<()>,
) -> Result<T, Box<dyn Error>> {
    match (operation, close) {
        (Ok(value), Ok(())) => Ok(value),
        (Err(error), Ok(())) => Err(error),
        (Ok(_), Err(error)) => Err(error.into()),
        (Err(operation_error), Err(close_error)) => Err(format!(
            "{operation_error}; additionally, closing the JSBSim connection failed: {close_error}"
        )
        .into()),
    }
}

fn read_until_prompt(connection: &mut TcpStream) -> io::Result<String> {
    let mut response = Vec::new();
    let mut buffer = [0_u8; 256];

    loop {
        let length = connection.read(&mut buffer)?;
        if length == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "JSBSim closed the command connection before sending a prompt",
            ));
        }

        response.extend_from_slice(&buffer[..length]);
        if response.ends_with(PROMPT.as_bytes()) {
            return String::from_utf8(response)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error));
        }
    }
}

fn validate_property(property: &str) -> Result<(), Box<dyn Error>> {
    if property.is_empty() || property.chars().any(char::is_whitespace) {
        return Err("Property name must be non-empty and contain no whitespace".into());
    }
    Ok(())
}

fn parse_finite(value: &str) -> Result<f64, Box<dyn Error>> {
    let value = value.parse::<f64>()?;
    if !value.is_finite() {
        return Err("Value must be finite".into());
    }
    Ok(value)
}

fn format_number(value: f64) -> String {
    value.to_string()
}

fn print_response(response: &str) {
    print!("{}", response.trim_end_matches(PROMPT).trim());
    println!();
}

fn parse_get_value(property: &str, response: &str) -> Result<f64, Box<dyn Error>> {
    let body = response.trim_end_matches(PROMPT).trim();
    let (returned_property, value) = body
        .rsplit_once('=')
        .ok_or_else(|| format!("Unexpected get response from JSBSim: {body}"))?;
    if returned_property.trim() != property {
        return Err(format!("JSBSim returned an unexpected property: {body}").into());
    }
    Ok(value.trim().parse()?)
}

#[cfg(test)]
mod tests {
    use super::{parse_finite, parse_get_value, validate_property};

    #[test]
    fn reads_property_value_from_jsbsim_response() {
        let value = parse_get_value(
            "fcs/aileron-cmd-norm",
            "fcs/aileron-cmd-norm =     0.020000\r\nJSBSim> ",
        )
        .unwrap();
        assert_eq!(value, 0.02);
    }

    #[test]
    fn rejects_invalid_property_names_and_non_finite_values() {
        assert!(validate_property("fcs/aileron-cmd-norm").is_ok());
        assert!(validate_property("fcs/aileron-cmd-norm 0").is_err());
        assert!(parse_finite("NaN").is_err());
        assert!(parse_finite("0.02").is_ok());
    }
}
