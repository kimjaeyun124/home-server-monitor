//! 사용자가 확인한 대화만 전송한다. 서버, 컨테이너, 터미널 엔티티에는 접근하지 않는다.
use crate::lab::Result;
use serde_json::{Value, json};
use std::time::Duration;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use url::{Host, Url};

pub const FORMATS: [&str; 5] = [
    "Responses",
    "Chat Completions",
    "Claude Messages",
    "Ollama",
    "JSON 봇",
];

pub struct Connection {
    url: Url,
    pub model: String,
    pub format: &'static str,
    key: String,
}

pub type Exchange = (String, String);

impl Connection {
    // 일반 API 주소 입력으로는 로컬 실행 경로를 선택할 수 없다.
    pub fn codex() -> Self {
        Self {
            url: Url::parse("stdio://").expect("App Server stdio URL"),
            model: String::new(),
            format: "Codex App Server",
            key: String::new(),
        }
    }

    pub fn is_codex(&self) -> bool {
        self.url.scheme() == "stdio"
    }

    pub fn new(address: &str, model: &str, format: &'static str, key: &str) -> Result<Self> {
        let url = Url::parse(address).map_err(|_| "전체 API 주소를 입력하세요.")?;
        let local = match url.host() {
            Some(Host::Ipv4(v)) => v.is_loopback(),
            Some(Host::Ipv6(v)) => v.is_loopback(),
            Some(Host::Domain(name)) => name == "localhost",
            None => return Err("호스트를 입력하세요."),
        };
        if url.scheme() != "https" && !(local && url.scheme() == "http") {
            return Err("HTTPS를 사용하세요. 이 Mac의 루프백 주소만 HTTP가 가능합니다.");
        }
        if url.query().is_some()
            || url.fragment().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.path() == "/"
            || address.contains(['\\', ' ', '@'])
        {
            return Err("로그인 정보·쿼리 없이 요청 경로까지 포함한 주소를 입력하세요.");
        }
        if !FORMATS.contains(&format) || (format != "JSON 봇" && model.is_empty()) {
            return Err("API 형식과 모델 ID를 확인하세요.");
        }
        if key.is_empty()
            && matches!(
                url.host_str(),
                Some("api.x.ai" | "api.openai.com" | "api.anthropic.com")
            )
        {
            return Err("해당 서비스의 API 키를 입력하세요.");
        }
        if !key.bytes().all(|c| c.is_ascii_graphic()) {
            return Err("키에는 공백을 넣을 수 없습니다.");
        }
        Ok(Self {
            url,
            model: model.into(),
            format,
            key: key.into(),
        })
    }

    pub fn endpoint(&self) -> &str {
        self.url.as_str()
    }
    pub fn host(&self) -> &str {
        if self.is_codex() {
            "이 Mac의 Codex CLI"
        } else {
            self.url.host_str().unwrap_or_default()
        }
    }

    fn payload(&self, history: &[Exchange], question: &str) -> Value {
        let mut messages = Vec::new();
        for (q, a) in history.iter().skip(history.len().saturating_sub(6)) {
            messages.push(json!({"role":"user","content":q}));
            messages.push(json!({"role":"assistant","content":a}));
        }
        if self.format == "JSON 봇" {
            return json!({"model":self.model,"message":question,"history":messages});
        }
        messages.push(json!({"role":"user","content":question}));
        match self.format {
            "Responses" => json!({"model":self.model,"input":messages,"store":false}),
            "Claude Messages" => json!({"model":self.model,"messages":messages,"max_tokens":1024}),
            _ => json!({"model":self.model,"messages":messages,"stream":false}),
        }
    }

    fn answer(&self, body: &Value) -> Result<String> {
        let parts = |array: &Value, kind: &str| {
            array
                .as_array()
                .into_iter()
                .flatten()
                .filter(|p| p["type"] == kind)
                .filter_map(|p| p["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        };
        let answer = match self.format {
            "Responses" => body["output"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|m| m["type"] == "message")
                .map(|m| parts(&m["content"], "output_text"))
                .collect::<Vec<_>>()
                .join("\n"),
            "Claude Messages" => parts(&body["content"], "text"),
            "Ollama" => body["message"]["content"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            "JSON 봇" => ["reply", "text", "response", "message"]
                .iter()
                .find_map(|field| body[*field].as_str())
                .unwrap_or_default()
                .to_owned(),
            _ => body["choices"][0]["message"]["content"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        };
        if answer.trim().is_empty() {
            return Err("텍스트 응답이 없습니다. API 형식과 모델 ID를 확인하세요.");
        }
        if answer.len() > 32_768 {
            return Err("응답이 너무 깁니다. 짧게 답하도록 요청하세요.");
        }
        Ok(answer)
    }

    pub fn send(&self, history: &[Exchange], question: &str) -> Result<String> {
        if self.is_codex() {
            return crate::codex::send(history, question);
        }
        // 주소가 바뀔 때 인증 헤더와 대화가 다른 호스트로 전달되지 않게 한다.
        let client: ureq::Agent = ureq::Agent::config_builder()
            .tls_config(
                TlsConfig::builder()
                    .provider(TlsProvider::NativeTls)
                    .root_certs(RootCerts::PlatformVerifier)
                    .build(),
            )
            .timeout_connect(Some(Duration::from_secs(8)))
            .timeout_global(Some(Duration::from_secs(60)))
            .proxy(None)
            .max_redirects(0)
            .http_status_as_error(false)
            .build()
            .into();
        let mut request = client
            .post(self.endpoint())
            .header("Content-Type", "application/json");
        if self.format == "Claude Messages" {
            request = request.header("anthropic-version", "2023-06-01");
            if !self.key.is_empty() {
                request = request.header("x-api-key", &self.key);
            }
        } else if !self.key.is_empty() {
            request = request.header("Authorization", format!("Bearer {}", self.key));
        }
        let mut response = request
            .send(self.payload(history, question).to_string().as_bytes())
            .map_err(|e| match e {
                ureq::Error::Timeout(_) => "응답이 늦어 연결을 종료했습니다.",
                _ => "API 연결에 실패했습니다. 주소와 인증서, 네트워크를 확인하세요.",
            })?;
        match response.status().as_u16() {
            200..=299 => {}
            300..=399 => {
                return Err("다른 주소로 이동하는 응답입니다. 최종 API 주소를 입력하세요.");
            }
            401 | 403 => return Err("인증 실패 · 키와 모델 접근 권한을 확인하세요."),
            404 => return Err("API 경로 또는 모델 ID를 찾지 못했습니다."),
            429 => return Err("요청 한도 또는 잔액을 확인하세요."),
            500..=599 => return Err("AI 서비스에 오류가 발생했습니다."),
            _ => return Err("요청이 거절됐습니다. API 형식과 모델을 확인하세요."),
        }
        let bytes = response
            .body_mut()
            .with_config()
            .limit(1024 * 1024)
            .read_to_vec()
            .map_err(|_| "응답을 읽을 수 없거나 1 MiB를 초과했습니다.")?;
        let body = serde_json::from_slice(&bytes)
            .map_err(|_| "JSON 응답이 아닙니다. API 주소를 확인하세요.")?;
        self.answer(&body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    #[test]
    fn endpoint_checks_happen_before_any_request() {
        for invalid in [
            "http://example.test/chat",
            "https://user:pass@example.test/chat",
            "https://example.test/chat?api_key=bad",
            "file:///tmp/chat",
            "https://example.test/",
            "https://example.test/chat#key",
        ] {
            assert!(Connection::new(invalid, "demo", "Responses", "").is_err());
        }
        assert!(Connection::new("https://api.x.ai/v1/responses", "demo", "Responses", "").is_err());
        assert!(
            Connection::new("https://example.test/chat", "demo", "Responses", "bad\nkey").is_err()
        );
        assert!(Connection::new("http://127.0.0.1:11434/api/chat", "demo", "Ollama", "").is_ok());
    }

    fn mock(status: u16, answer: Value) -> (String, std::thread::JoinHandle<(String, Value)>) {
        let local = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/test", local.local_addr().unwrap());
        let task = std::thread::spawn(move || {
            let (mut stream, _) = local.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut reader = BufReader::new(&stream);
            let mut headers = String::new();
            loop {
                let mut line = String::new();
                assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
                headers.push_str(&line.to_ascii_lowercase());
            }
            let n = headers
                .lines()
                .find_map(|l| l.strip_prefix("content-length: "))
                .unwrap()
                .parse()
                .unwrap();
            let mut bytes = vec![0; n];
            reader.read_exact(&mut bytes).unwrap();
            let data = answer.to_string();
            write!(stream,"HTTP/1.1 {status} Test\r\nLocation: /redirect\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}",data.len()).unwrap();
            (headers, serde_json::from_slice(&bytes).unwrap())
        });
        (url, task)
    }

    #[test]
    fn five_api_formats_send_only_conversation_and_decode_their_own_reply() {
        let history = (0..8)
            .map(|i| (format!("q{i}"), format!("a{i}")))
            .collect::<Vec<_>>();
        for (format, response) in [
            (
                "Responses",
                json!({"output":[{"type":"message","content":[{"type":"output_text","text":"답변"}]}]}),
            ),
            (
                "Chat Completions",
                json!({"choices":[{"message":{"content":"답변"}}]}),
            ),
            (
                "Claude Messages",
                json!({"content":[{"type":"text","text":"답변"}]}),
            ),
            ("Ollama", json!({"message":{"content":"답변"}})),
            ("JSON 봇", json!({"reply":"답변"})),
        ] {
            let (url, service) = mock(200, response);
            let api = Connection::new(&url, "my-model", format, "test-token").unwrap();
            assert_eq!(api.send(&history, "질문").unwrap(), "답변");
            let (header, payload) = service.join().unwrap();
            assert!(header.starts_with("post /test "));
            if format == "Claude Messages" {
                assert!(header.contains("x-api-key: test-token"));
                assert!(!header.contains("authorization:"));
                assert!(header.contains("anthropic-version:"));
            } else {
                assert!(header.contains("authorization: bearer test-token"));
            }
            assert_eq!(payload["model"], "my-model");
            let field = match format {
                "Responses" => {
                    assert_eq!(payload["store"], false);
                    "input"
                }
                "JSON 봇" => {
                    assert_eq!(payload["message"], "질문");
                    "history"
                }
                _ => "messages",
            };
            let messages = payload[field].as_array().unwrap();
            assert_eq!(messages[0]["content"], "q2");
            assert_eq!(messages[11]["content"], "a7");
            if format != "JSON 봇" {
                assert_eq!(messages[12]["content"], "질문");
            }
            let body = payload.to_string();
            assert!(!body.contains("test-token") && !body.contains("G10"));
        }
    }

    #[test]
    fn redirect_and_provider_errors_never_display_the_response_body() {
        for (status, expected) in [
            (302, "최종 API"),
            (401, "인증"),
            (429, "한도"),
            (200, "텍스트 응답"),
        ] {
            let (url, service) = mock(status, json!({"error":"sensitive-echo"}));
            let api = Connection::new(&url, "demo", "Responses", "test").unwrap();
            let problem = api.send(&[], "example").unwrap_err();
            assert!(problem.contains(expected), "{status}: {problem}");
            assert!(!problem.contains("sensitive-echo"));
            service.join().unwrap();
        }
    }
}
