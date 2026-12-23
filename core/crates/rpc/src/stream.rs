//! Minimal streaming trait and boxed alias hiding third-party stream crates from callers.

use std::pin::Pin;

use futures::Stream;

use crate::error::RpcResult;

/// Trait boundary implemented by server-streaming responses exposed by `fugue-rpc`.
pub trait EventStream<T>: Stream<Item = RpcResult<T>> + Send {}

impl<T, S> EventStream<T> for S where S: Stream<Item = RpcResult<T>> + Send {}

/// Type-erased, heap-allocated event stream returned across the `fugue-rpc` boundary.
pub type BoxEventStream<T> = Pin<Box<dyn EventStream<T>>>;
