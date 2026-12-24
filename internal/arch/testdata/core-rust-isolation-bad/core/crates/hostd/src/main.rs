fn main() {
    let _ = connectrpc::error::ErrorCode::Internal;
    let _ = rmcp::model::ProtocolVersion::LATEST;
    let _ = hyper_util::rt::TokioIo::new(());
    let _ = http_body_util::Full::new(());
}
