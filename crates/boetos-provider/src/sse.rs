use crate::ProviderError;

const MAX_EVENT_BYTES: usize = 256 * 1024;

/// Incremental SSE framing, independent of HTTP chunk boundaries and UTF-8 splits.
pub(crate) struct SseDecoder {
    line: Vec<u8>,
    data: Vec<u8>,
    carriage_return: bool,
    first_line: bool,
}

impl SseDecoder {
    pub(crate) fn new() -> Self {
        Self {
            line: Vec::new(),
            data: Vec::new(),
            carriage_return: false,
            first_line: true,
        }
    }

    pub(crate) fn push(&mut self, byte: u8) -> Result<Option<Vec<u8>>, ProviderError> {
        let after_carriage_return = self.carriage_return;
        self.carriage_return = byte == b'\r';
        match byte {
            b'\n' if after_carriage_return => Ok(None),
            b'\n' | b'\r' => self.end_line(),
            _ => {
                if self.line.len() == MAX_EVENT_BYTES {
                    return Err(ProviderError::InvalidOutput);
                }
                self.line.push(byte);
                Ok(None)
            }
        }
    }

    fn end_line(&mut self) -> Result<Option<Vec<u8>>, ProviderError> {
        let mut line = self.line.as_slice();
        if self.first_line {
            self.first_line = false;
            line = line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(line);
        }
        let result = if line.is_empty() && !self.data.is_empty() {
            // Every data field is followed by one separator, including an empty field.
            self.data.pop();
            Some(std::mem::take(&mut self.data))
        } else {
            if let Some(value) = line
                .strip_prefix(b"data:")
                .or_else(|| (line == b"data").then_some(&[]))
            {
                let value = value.strip_prefix(b" ").unwrap_or(value);
                if self.data.len() + value.len() + 1 > MAX_EVENT_BYTES {
                    return Err(ProviderError::InvalidOutput);
                }
                self.data.extend_from_slice(value);
                self.data.push(b'\n');
            }
            None
        };
        self.line.clear();
        Ok(result)
    }
}
