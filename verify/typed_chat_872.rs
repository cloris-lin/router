async fn consistent_hash_chat_worker(
    router: &Router,
    mut body: serde_json::Value,
    prompt: &str,
    headers: Option<&HeaderMap>,
) -> String {
    body["model"] = serde_json::json!("test");
    body["messages"] = serde_json::json!([{"role": "user", "content": prompt}]);
    let request: ChatCompletionRequest = serde_json::from_value(body).unwrap();
    let policy = router.policy_for_model(None);
    let placement = typed_placement::TypedPlacement::new(
        router,
        &request,
        headers,
        "/v1/chat/completions",
        None,
        None,
        None,
        None,
    );
    let (selected, _) = placement
        .select(policy.as_ref(), None, None, &[], 0, None)
        .await
        .unwrap();
    selected.worker.url().to_owned()
}

async fn check_typed_chat_identity(field: &str) {
    use serde_json::json;
    let router = create_test_consistent_hash_router();
    // Vary both prompt and arrival order so neither prompt hashing nor round robin can pass.
    let mut initial = Vec::new();
    for i in 0..32 {
        let id = format!("customer-{i}");
        initial
            .push(consistent_hash_chat_worker(&router, json!({(field): id}), "same", None).await);
    }
    assert!(
        initial.iter().any(|url| url != &initial[0]),
        "{field} collapsed onto one worker"
    );
    for i in (0..32).rev() {
        let mut body = json!({(field): format!("customer-{i}")});
        if field == "user" {
            body["session_id"] = json!(format!("other-session-{i}"));
        }
        if field != "user_id" {
            body["user_id"] = json!(format!("other-user-{i}"));
        }
        let next = consistent_hash_chat_worker(&router, body, &format!("turn-{i}"), None).await;
        assert_eq!(initial[i], next, "{field} changed worker for ID {i}");
    }
}

#[tokio::test]
async fn consistent_hash_typed_chat_user() {
    check_typed_chat_identity("user").await;
}

#[tokio::test]
async fn consistent_hash_typed_chat_session_id() {
    check_typed_chat_identity("session_id").await;
}

#[tokio::test]
async fn consistent_hash_typed_chat_user_id() {
    check_typed_chat_identity("user_id").await;
}

#[tokio::test]
async fn consistent_hash_typed_chat_prefers_headers_then_nested_session() {
    use serde_json::json;
    let router = create_test_consistent_hash_router();
    let mut headers = HeaderMap::new();
    headers.insert("x-user-id", HeaderValue::from_static("header-owner"));
    let header = consistent_hash_chat_worker(&router, json!({}), "first", Some(&headers)).await;
    let mut sessions = std::collections::HashSet::new();
    for i in 0..32 {
        let mut body = json!({"session_params": {"session_id": format!("session-{i}")}});
        let nested = consistent_hash_chat_worker(&router, body.clone(), "first", None).await;
        body["user"] = json!("other-user");
        assert_eq!(
            consistent_hash_chat_worker(&router, body.clone(), "next", None).await,
            nested
        );
        assert_eq!(
            consistent_hash_chat_worker(&router, body, "next", Some(&headers)).await,
            header
        );
        sessions.insert(nested);
    }
    assert!(sessions.len() > 1);
}
