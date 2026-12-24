use std::fmt;

#[derive(Debug)]
pub struct AppError {
    pub kind: &'static str,
    pub message: String,
    pub hint: Option<String>,
}

impl AppError {
    pub fn invalid_arg(msg: impl Into<String>) -> Self {
        Self { kind: "InvalidArgument", message: msg.into(), hint: None }
    }

    pub fn not_found(msg: impl Into<String>) -> Self {
        Self { kind: "NotFound", message: msg.into(), hint: None }
    }

    pub fn io(msg: impl Into<String>) -> Self {
        Self { kind: "IoError", message: msg.into(), hint: None }
    }

    pub fn xml(msg: impl Into<String>) -> Self {
        Self { kind: "XmlError", message: msg.into(), hint: None }
    }

    pub fn process(msg: impl Into<String>) -> Self {
        Self { kind: "ProcessError", message: msg.into(), hint: None }
    }

    pub fn missing_tool(msg: impl Into<String>) -> Self {
        Self { kind: "MissingBinary", message: msg.into(), hint: None }
    }

    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.kind, self.message)
    }
}

impl std::error::Error for AppError {}

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        Self::io(e.to_string())
    }
}

impl From<serde_json::Error> for AppError {
    fn from(e: serde_json::Error) -> Self {
        Self::invalid_arg(format!("JSON error: {e}"))
    }
}

impl From<quick_xml::Error> for AppError {
    fn from(e: quick_xml::Error) -> Self {
        Self::xml(e.to_string())
    }
}

pub type AppResult<T> = Result<T, AppError>;
