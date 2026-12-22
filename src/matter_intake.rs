use reqwest::blocking::Client;
use serde_json::{json, Value};
use std::env;

#[derive(Debug, Clone, PartialEq, Eq)]
enum ServiceError {
    MissingKey,
    Api(String),
    Transport(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MatterIntake {
    matter_id: String,
    document_key: String,
    content_type: String,
    part_size: usize,
    idempotency_key: String,
}

impl MatterIntake {
    fn new(
        matter_id: &str,
        document_key: &str,
        content_type: &str,
        part_size: usize,
    ) -> Result<Self, ServiceError> {
        if matter_id.is_empty() || document_key.is_empty() || part_size == 0 {
            return Err(ServiceError::Api(
                "matter intake requires a key and part size".into(),
            ));
        }
        Ok(Self {
            matter_id: matter_id.into(),
            document_key: document_key.into(),
            content_type: content_type.into(),
            part_size,
            idempotency_key: matter_id.into(),
        })
    }

    fn parts_for(&self, bytes: usize) -> usize {
        bytes.div_ceil(self.part_size)
    }
}

#[derive(Debug, serde::Deserialize)]
struct Envelope<T> {
    ok: bool,
    data: Option<T>,
    error: Option<Value>,
}

#[derive(Debug)]
struct InfraiClient {
    key: String,
    base_url: String,
    http: Client,
}

impl InfraiClient {
    fn from_env() -> Result<Self, ServiceError> {
        let key = env::var("INFRAI_API_KEY").map_err(|_| ServiceError::MissingKey)?;
        Ok(Self {
            key,
            base_url: "https://api.infrai.cc".into(),
            http: Client::new(),
        })
    }

    fn request(&self, method: &str, path: &str, body: Value) -> Result<Value, ServiceError> {
        let response = self
            .http
            .request(
                method.parse().unwrap(),
                format!("{}{}", self.base_url, path),
            )
            .bearer_auth(&self.key)
            .json(&body)
            .send()
            .map_err(|error| ServiceError::Transport(error.to_string()))?;
        let status = response.status();
        let envelope: Envelope<Value> = response
            .json()
            .map_err(|error| ServiceError::Transport(error.to_string()))?;
        if !status.is_success() {
            return Err(ServiceError::Api(
                envelope
                    .error
                    .map(format_api_error)
                    .unwrap_or_else(|| format!("HTTP {}", status)),
            ));
        }
        decode_envelope(envelope)
    }

    fn request_without_body(&self, method: &str, path: &str) -> Result<Value, ServiceError> {
        let response = self
            .http
            .request(
                method.parse().unwrap(),
                format!("{}{}", self.base_url, path),
            )
            .bearer_auth(&self.key)
            .send()
            .map_err(|error| ServiceError::Transport(error.to_string()))?;
        let status = response.status();
        let envelope: Envelope<Value> = response
            .json()
            .map_err(|error| ServiceError::Transport(error.to_string()))?;
        if !status.is_success() {
            return Err(ServiceError::Api(
                envelope
                    .error
                    .map(format_api_error)
                    .unwrap_or_else(|| format!("HTTP {}", status)),
            ));
        }
        decode_envelope(envelope)
    }

    fn create_bucket(&self, bucket: &str) -> Result<(), ServiceError> {
        self.request("POST", "/v1/storage/bucket/create", json!({"name": bucket}))?;
        Ok(())
    }

    fn create_upload(&self, bucket: &str, intake: &MatterIntake) -> Result<String, ServiceError> {
        // The domain call is storage.multipart.create.
        let body = format!(
            "{{\"key\":\"{}\",\"content_type\":\"{}\",\"idempotency_key\":\"{}\"}}",
            intake.document_key, intake.content_type, intake.idempotency_key
        );
        let response = self.request(
            "POST",
            &format!("/v1/storage/multipart/create/{}", bucket),
            serde_json::from_str(&body).unwrap(),
        )?;
        response
            .get("upload_id")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| ServiceError::Api("create upload response had no upload_id".into()))
    }

    fn presign_part(&self, upload_id: &str, part_number: u32) -> Result<Value, ServiceError> {
        let body = format!(
            "{{\"upload_id\":\"{}\",\"part_number\":{},\"idempotency_key\":\"part-{}-{}\"}}",
            upload_id, part_number, upload_id, part_number
        );
        self.request(
            "POST",
            &format!(
                "/v1/storage/multipart/presign_part/{}/{}",
                upload_id, part_number
            ),
            serde_json::from_str(&body).unwrap(),
        )
    }

    fn upload_part(
        &self,
        upload_id: &str,
        part_number: u32,
        data_base64: &str,
    ) -> Result<Value, ServiceError> {
        self.request(
            "PUT",
            &format!(
                "/v1/storage/multipart/upload_part/{}/{}",
                upload_id, part_number
            ),
            json!({"upload_id": upload_id, "part_number": part_number, "data_base64": data_base64}),
        )
    }

    fn complete_upload(&self, upload_id: &str, parts: Value) -> Result<(), ServiceError> {
        self.request(
            "POST",
            &format!("/v1/storage/multipart/complete/{}", upload_id),
            json!({"parts": parts, "idempotency_key": format!("complete-{}", upload_id)}),
        )?;
        Ok(())
    }

    fn delete_object(&self, bucket: &str, key: &str) -> Result<(), ServiceError> {
        self.request(
            "DELETE",
            &format!("/v1/storage/object/delete/{}/{}", bucket, key),
            json!({}),
        )?;
        Ok(())
    }

    fn object_exists(&self, bucket: &str, key: &str) -> Result<bool, ServiceError> {
        let objects =
            self.request_without_body("GET", &format!("/v1/storage/object/list/{}", bucket))?;
        Ok(value_contains_key(&objects, key))
    }

    fn delete_bucket(&self, bucket: &str) -> Result<(), ServiceError> {
        self.request(
            "DELETE",
            &format!("/v1/storage/bucket/delete/{}", bucket),
            json!({}),
        )?;
        Ok(())
    }
}

fn value_contains_key(value: &Value, key: &str) -> bool {
    match value {
        Value::Array(values) => values.iter().any(|value| value_contains_key(value, key)),
        Value::Object(map) => {
            map.get("key").and_then(Value::as_str) == Some(key)
                || map.values().any(|value| value_contains_key(value, key))
        }
        _ => false,
    }
}

fn decode_envelope<T>(envelope: Envelope<T>) -> Result<T, ServiceError> {
    if envelope.ok {
        envelope
            .data
            .ok_or_else(|| ServiceError::Api("successful response had no data".into()))
    } else {
        Err(ServiceError::Api(
            envelope
                .error
                .map(format_api_error)
                .unwrap_or_else(|| "request rejected".into()),
        ))
    }
}

fn format_api_error(error: Value) -> String {
    error
        .get("message")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| error.to_string())
}

fn choose_delivery(deadline_days: u32, signed: bool) -> &'static str {
    if signed && deadline_days <= 3 {
        "deliver-and-follow-up"
    } else {
        "hold-for-review"
    }
}

fn main() {
    let mut intake = MatterIntake::new(
        "matter-104",
        "matters/104/signed-order.pdf",
        "application/pdf",
        8 * 1024 * 1024,
    )
    .expect("valid intake");
    let run_nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system clock is before Unix epoch")
        .as_nanos();
    intake.idempotency_key = format!("{}-{}-{}", intake.matter_id, std::process::id(), run_nonce);
    println!(
        "matter={} parts_for_20MiB={} decision={}",
        intake.matter_id,
        intake.parts_for(20 * 1024 * 1024),
        choose_delivery(2, true)
    );
    if env::var("INFRAI_API_KEY").is_ok() {
        let client = InfraiClient::from_env().expect("INFRAI_API_KEY is set");
        let bucket = format!("legal-matters-{}", std::process::id());
        client.create_bucket(&bucket).expect("create bucket");
        let upload_id = client
            .create_upload(&bucket, &intake)
            .expect("create multipart upload");
        client.presign_part(&upload_id, 1).expect("presign part");
        let uploaded = client
            .upload_part(&upload_id, 1, "c2lnbmVkIGRvY3VtZW50Cg==")
            .expect("upload part");
        let etag = uploaded
            .get("etag")
            .cloned()
            .unwrap_or_else(|| json!("part-1"));
        client
            .complete_upload(&upload_id, json!([{"part_number": 1, "etag": etag}]))
            .expect("complete upload");
        client
            .delete_object(&bucket, &intake.document_key)
            .expect("delete object");
        assert!(
            !client
                .object_exists(&bucket, &intake.document_key)
                .expect("list objects after deletion"),
            "deleted object is still listed"
        );
        client.delete_bucket(&bucket).expect("delete bucket");
        println!("live storage smoke test passed");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urgent_signed_document_is_delivered_and_followed_up() {
        assert_eq!(choose_delivery(3, true), "deliver-and-follow-up");
        assert_eq!(choose_delivery(4, true), "hold-for-review");
        assert_eq!(choose_delivery(2, false), "hold-for-review");
    }
}
