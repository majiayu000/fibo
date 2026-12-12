//! Outbound HTTPS uses exactly one origin and two paths. Never follow a redirect,
//! accept a caller's URL, log response bodies or trust ticket acceptance as delivery.
use axum::body::Bytes;
use fibo_remote::ops::push::{Delivery, Kind, Language};
use http_body_util::{BodyExt, Full, Limited};
use hyper::{header, Request};
use hyper_util::rt::TokioIo;
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};
use tokio::net::TcpStream;
use tokio_rustls::{rustls, TlsConnector};

const HOST: &str = "exp.host";
const SEND: &str = "/--/api/v2/push/send";
const RECEIPTS: &str = "/--/api/v2/push/getReceipts";

pub(super) struct Client {
    authorization: header::HeaderValue,
    tls: TlsConnector,
    #[cfg(test)]
    pub(super) simulated: std::sync::Mutex<Option<Simulation>>,
}

#[cfg(test)]
pub(super) struct Simulation {
    pub(super) calls: Vec<(String, Value)>,
    pub(super) replies: std::collections::VecDeque<Result>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Result {
    Ticket(String),
    Accepted,
    Invalid,
    /// Explicit refusal, such as an HTTP 429. A connection error is ambiguous.
    RefusedBusy,
    Pending,
    Failed,
}

pub(super) fn message(d: &Delivery, now: u64) -> Value {
    let body = match (d.language, d.kind) {
        (Language::Zh, Kind::Approval) => "有一项审批在等你",
        (Language::Zh, Kind::Waiting) => "有一个新问题待答复",
        (Language::Zh, Kind::Error) => "有一个会话遇到错误",
        (Language::Zh, Kind::Done) => "有新的结果可以查看",
        (Language::En, Kind::Approval) => "An approval is waiting for you",
        (Language::En, Kind::Waiting) => "A question needs your answer",
        (Language::En, Kind::Error) => "A conversation encountered an error",
        (Language::En, Kind::Done) => "A turn is ready for review",
    };
    let mut payload = json!({
        "to": d.token, "title": "Fibo", "body": body, "sound": "default",
        "channelId": "fibo", "ttl": d.expires.saturating_sub(now),
        "data": { "fibo": 1, "notice": d.notice, "proof": d.proof },
    });
    if d.allow_once && d.kind == Kind::Approval {
        payload["categoryId"] = json!("fiboApproval");
    }
    payload
}

pub(super) fn parse(value: &Value, receipt: Option<&str>) -> Result {
    if value.get("errors").is_some() {
        return Result::Failed;
    }
    let data = match receipt {
        Some(id)
            if value["data"]
                .as_object()
                .is_some_and(|m| !m.contains_key(id)) =>
        {
            return Result::Pending
        }
        Some(id) => &value["data"][id],
        None => &value["data"],
    };
    match data["status"].as_str() {
        Some("error") if data["details"]["error"] == "DeviceNotRegistered" => Result::Invalid,
        Some("error") if data["details"]["error"] == "MessageRateExceeded" => Result::RefusedBusy,
        Some("ok") if receipt.is_some() => Result::Accepted,
        Some("ok") => data["id"]
            .as_str()
            .filter(|id| {
                !id.is_empty()
                    && id.len() <= 128
                    && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
            .map_or(Result::Failed, |id| Result::Ticket(id.to_owned())),
        _ => Result::Failed,
    }
}

pub(super) fn rejection(status: hyper::StatusCode, receipt: bool) -> Option<Result> {
    match status {
        hyper::StatusCode::TOO_MANY_REQUESTS => Some(Result::RefusedBusy),
        s if s.is_server_error() && receipt => Some(Result::Pending),
        s if s.is_success() => None,
        _ => Some(Result::Failed),
    }
}

impl Client {
    pub(super) fn new(token: &str) -> Option<Self> {
        if token.is_empty() || !token.bytes().all(|b| b.is_ascii_graphic()) {
            return None;
        }
        let mut authorization = header::HeaderValue::from_str(&format!("Bearer {token}")).ok()?;
        authorization.set_sensitive(true);
        let roots =
            rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let config = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .ok()?
        .with_root_certificates(roots)
        .with_no_client_auth();
        Some(Self {
            authorization,
            tls: TlsConnector::from(Arc::new(config)),
            #[cfg(test)]
            simulated: std::sync::Mutex::default(),
        })
    }

    pub(super) async fn send(&self, payload: Value) -> Result {
        self.post(payload, None).await
    }

    pub(super) async fn receipt(&self, id: &str) -> Result {
        self.post(json!({"ids":[id]}), Some(id)).await
    }

    async fn post(&self, value: Value, receipt: Option<&str>) -> Result {
        let endpoint = if receipt.is_some() { RECEIPTS } else { SEND };
        #[cfg(test)]
        if let Some(script) = self.simulated.lock().unwrap().as_mut() {
            script.calls.push((endpoint.into(), value));
            return script.replies.pop_front().expect("unexpected Expo request");
        }
        let task = async {
            let tcp = TcpStream::connect((HOST, 443)).await.ok()?;
            let tls = self.tls.connect(HOST.try_into().ok()?, tcp).await.ok()?;
            let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(tls))
                .await
                .ok()?;
            let request = Request::post(endpoint)
                .header(header::HOST, HOST)
                .header(header::AUTHORIZATION, self.authorization.clone())
                .header(header::ACCEPT, "application/json")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::CONNECTION, "close")
                .body(Full::new(Bytes::from(serde_json::to_vec(&value).ok()?)))
                .ok()?;
            let exchange = async {
                let response = sender.send_request(request).await.ok()?;
                if let Some(result) = rejection(response.status(), receipt.is_some()) {
                    return Some(result);
                }
                let bytes = Limited::new(response.into_body(), 32 * 1024)
                    .collect()
                    .await
                    .ok()?
                    .to_bytes();
                let data = serde_json::from_slice(&bytes).ok()?;
                Some(parse(&data, receipt))
            };
            // Dropping the timeout must close the socket, including the connection driver.
            tokio::pin!(exchange);
            tokio::select! {
                result = &mut exchange => result,
                _ = connection => exchange.await,
            }
        };
        tokio::time::timeout(Duration::from_secs(10), task)
            .await
            .ok()
            .flatten()
            .unwrap_or(Result::Failed)
    }
}
