//! Blocking calls to the server's HTTP API.

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::time::Duration;
use ureq::{Agent, http::Request};

pub struct Api {
    agent: Agent,
    base: String,
}

#[derive(Debug)]
pub struct Fail {
    /// 0 when the server could not be reached.
    pub status: u16,
    pub text: String,
}

impl Fail {
    /// Worth trying again later.
    pub fn temporary(&self) -> bool {
        matches!(self.status, 0 | 401 | 408 | 429 | 500..)
    }
}

impl Api {
    pub fn new(base: &str) -> Self {
        let agent = Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(40)))
            .timeout_connect(Some(Duration::from_secs(12)))
            .http_status_as_error(false)
            .build()
            .into();
        Self {
            agent,
            base: base.trim_end_matches('/').into(),
        }
    }

    pub fn post<T: DeserializeOwned>(
        &self,
        path: &str,
        token: &str,
        body: &impl Serialize,
    ) -> Result<T, Fail> {
        let b = self.send(
            path,
            token,
            None,
            &serde_json::to_vec(body).expect("serializable"),
        )?;
        serde_json::from_slice(&b).map_err(|e| Fail {
            status: 0,
            text: e.to_string(),
        })
    }

    pub fn get<T: DeserializeOwned>(&self, path: &str, token: &str) -> Result<T, Fail> {
        let offline = |_| Fail {
            status: 0,
            text: "Tidak ada koneksi internet".into(),
        };
        let mut res = self
            .agent
            .get(format!("{}/api{path}", self.base))
            .header("authorization", format!("Bearer {token}"))
            .call()
            .map_err(offline)?;
        let status = res.status().as_u16();
        let body = res.body_mut().read_to_vec().map_err(offline)?;
        if !(200..300).contains(&status) {
            return Err(Fail {
                status,
                text: String::from_utf8_lossy(&body).into(),
            });
        }
        serde_json::from_slice(&body).map_err(|e| Fail {
            status: 0,
            text: e.to_string(),
        })
    }

    pub fn send(
        &self,
        path: &str,
        token: &str,
        sig: Option<&str>,
        body: &[u8],
    ) -> Result<Vec<u8>, Fail> {
        let offline = |_| Fail {
            status: 0,
            text: "Tidak ada koneksi internet".into(),
        };
        let mut r = Request::post(format!("{}/api{path}", self.base))
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {token}"));
        if let Some(s) = sig {
            r = r.header("x-moto-sig", s);
        }
        let r = r.body(body).map_err(|e| Fail {
            status: 400,
            text: e.to_string(),
        })?;
        let mut res = self.agent.run(r).map_err(offline)?;
        let body = res.body_mut().read_to_vec().map_err(offline)?;
        if res.status().is_success() {
            return Ok(body);
        }
        #[derive(Deserialize)]
        struct Message {
            error: String,
        }
        Err(Fail {
            status: res.status().as_u16(),
            text: serde_json::from_slice::<Message>(&body)
                .map_or_else(|_| "Server sedang bermasalah".into(), |m| m.error),
        })
    }
}
