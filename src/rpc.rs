use futures::{StreamExt, stream::FuturesUnordered};
use log::debug;
use reqwest::{Client, redirect::Policy};
use serde::{Serialize, de::DeserializeOwned};
use std::{cmp::min, io, net::SocketAddr};
use tokio::time::{Duration, sleep};

// Duration constants
const EXPONENTIAL_BACKOFF_MIN: Duration = Duration::from_millis(50);
const EXPONENTIAL_BACKOFF_MAX: Duration = Duration::from_secs(1);
const EXPONENTIAL_BACKOFF_MULTIPLIER: u32 = 2;

// Create an HTTP client that sends RPCs directly to the configured peers.
pub fn new_client() -> io::Result<Client> {
    Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .build()
        .map_err(io::Error::other)
}

// Send a request without retries.
async fn try_to_send<T: DeserializeOwned>(
    client: &Client,
    node: SocketAddr,
    endpoint: &str,
    payload: &impl Serialize,
) -> io::Result<T> {
    // Send the JSON request to the peer.
    let response = client
        .post(format!("http://{node}{endpoint}"))
        .json(payload)
        .send()
        .await
        .map_err(io::Error::other)?;

    // Require a successful status from the peer.
    let status = response.status();
    if !status.is_success() {
        return Err(io::Error::other(format!(
            "Peer {node} returned {status} for {endpoint}.",
        )));
    }

    // Parse the response as the RPC's expected type.
    response.json().await.map_err(io::Error::other)
}

// Send a request, retrying with exponential backoff until it succeeds.
async fn send<T: DeserializeOwned>(
    client: &Client,
    node: SocketAddr,
    endpoint: &str,
    payload: &impl Serialize,
) -> T {
    // The delay between requests
    let mut delay = EXPONENTIAL_BACKOFF_MIN;

    // Retry until the request succeeds.
    loop {
        // Send the request.
        match try_to_send(client, node, endpoint, payload).await {
            Ok(response) => {
                return response;
            }
            Err(error) => {
                // Log the error.
                debug!("Received error: {error}");
            }
        }

        // Sleep before retrying.
        sleep(delay).await;
        delay = min(
            delay * EXPONENTIAL_BACKOFF_MULTIPLIER,
            EXPONENTIAL_BACKOFF_MAX,
        );
    }
}

// Send a request to all nodes without retries. Return once all responses come in.
pub async fn try_to_broadcast<T: DeserializeOwned>(
    client: &Client,
    nodes: &[SocketAddr],
    endpoint: &str,
    payload: &impl Serialize,
) -> Vec<Result<T, io::Error>> {
    nodes
        .iter()
        .map(|node| try_to_send(client, *node, endpoint, payload))
        .collect::<FuturesUnordered<_>>()
        .collect()
        .await
}

// Send a request to all nodes with retries. Return once a majority of responses come in.
pub async fn broadcast_quorum<T: DeserializeOwned>(
    client: &Client,
    nodes: &[SocketAddr],
    endpoint: &str,
    payload: &impl Serialize,
) -> Vec<T> {
    nodes
        .iter()
        .map(|node| send(client, *node, endpoint, payload))
        .collect::<FuturesUnordered<_>>()
        .take(nodes.len() / 2 + 1)
        .collect()
        .await
}
