use std::{
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    time::Duration,
};

const PROMPT: &str = "JSBSim> ";

pub struct Console {
    connection: TcpStream,
}

impl Console {
    pub fn connect(address: SocketAddr, timeout: Duration) -> io::Result<Self> {
        let mut connection = TcpStream::connect_timeout(&address, timeout)?;
        connection.set_read_timeout(Some(timeout))?;
        connection.set_write_timeout(Some(timeout))?;
        connection.set_nodelay(true)?;

        let greeting = read_until_prompt(&mut connection)?;
        if !greeting.starts_with("Connected to JSBSim server") {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Unexpected JSBSim greeting: {}", greeting.trim()),
            ));
        }

        Ok(Self { connection })
    }

    pub fn get(&mut self, property: &str) -> io::Result<f64> {
        validate_property(property)?;
        let response = self.send_command(&format!("get {property}"))?;
        parse_get_value(property, &response)
    }

    pub fn set(&mut self, property: &str, value: f64) -> io::Result<()> {
        validate_property(property)?;
        if !value.is_finite() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "JSBSim property value must be finite",
            ));
        }

        let response = self.send_command(&format!("set {property} {value}"))?;
        if !response.contains("set successful") {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("JSBSim rejected the set command: {}", response.trim()),
            ));
        }

        Ok(())
    }

    pub fn close(&mut self) -> io::Result<()> {
        self.connection.write_all(b"quit\r\n")?;

        let mut response = String::new();
        self.connection.read_to_string(&mut response)?;
        if !response.contains("Closing connection") {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Unexpected JSBSim close response: {}", response.trim()),
            ));
        }

        Ok(())
    }

    fn send_command(&mut self, command: &str) -> io::Result<String> {
        self.connection.write_all(command.as_bytes())?;
        self.connection.write_all(b"\r\n")?;
        read_until_prompt(&mut self.connection)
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

fn validate_property(property: &str) -> io::Result<()> {
    if property.is_empty() || property.chars().any(char::is_whitespace) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Property name must be non-empty and contain no whitespace",
        ));
    }
    Ok(())
}

fn parse_get_value(property: &str, response: &str) -> io::Result<f64> {
    let body = response.trim_end_matches(PROMPT).trim();
    let (returned_property, value) = body.rsplit_once('=').ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Unexpected get response from JSBSim: {body}"),
        )
    })?;
    if returned_property.trim() != property {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("JSBSim returned an unexpected property: {body}"),
        ));
    }

    let value = value.trim().parse::<f64>().map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("JSBSim returned a non-numeric property value: {error}"),
        )
    })?;
    if !value.is_finite() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("JSBSim returned a non-finite value for {property}"),
        ));
    }

    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::{parse_get_value, validate_property};

    #[test]
    fn parses_numeric_jsbsim_property_response() {
        assert_eq!(
            parse_get_value(
                "fcs/aileron-cmd-norm",
                "fcs/aileron-cmd-norm =     0.020000\r\nJSBSim> ",
            )
            .unwrap(),
            0.02
        );
    }

    #[test]
    fn rejects_invalid_property_names_and_responses() {
        assert!(validate_property("fcs/aileron-cmd-norm").is_ok());
        assert!(validate_property("fcs/aileron-cmd-norm 0").is_err());
        assert!(parse_get_value("fcs/aileron-cmd-norm", "Unknown property\r\nJSBSim> ").is_err());
    }
}
