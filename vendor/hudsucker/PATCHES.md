AppWatch-specific changes to hudsucker 0.25.0:

- Expose the raw TLS ClientHello through `HttpHandler::on_client_hello` for JA4.
- Propagate `HttpHandler::websocket_request_id()` to both WebSocket directions
  through `WebSocketContext`, so messages are associated with their upgrade request.

Preserve these changes when updating the vendored dependency.
