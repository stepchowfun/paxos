use crate::state::{self, ProposalNumber};
use axum::{
    Json, Router,
    extract::State,
    http::{StatusCode, header::CONTENT_TYPE},
    routing::{get, post},
};
use log::{debug, error, info};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Write},
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::{net::TcpListener, sync::RwLock};

// We embed the favicon directly into the compiled binary.
const FAVICON_DATA: &[u8] = include_bytes!("../resources/favicon.ico");

// Endpoints
pub const PREPARE_ENDPOINT: &str = "/prepare";
pub const ACCEPT_ENDPOINT: &str = "/accept";
pub const CHOOSE_ENDPOINT: &str = "/choose";

// Request type for the "prepare" endpoint
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PrepareRequest {
    pub proposal_number: Option<ProposalNumber>,
}

// Response type for the "prepare" endpoint
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PrepareResponse {
    pub accepted_proposal: Option<(ProposalNumber, String)>,
}

// Logic for the "prepare" endpoint
fn prepare(
    request: &PrepareRequest,
    state: &mut (state::Durable, state::Volatile),
) -> PrepareResponse {
    debug!(
        "Received prepare request:\n{}",
        yaml_serde::to_string(request).unwrap(), // Serialization is safe.
    );

    if let Some(requested_proposal_number) = request.proposal_number {
        match &state.0.min_proposal_number {
            Some(proposal_number) => {
                if requested_proposal_number > *proposal_number {
                    state.0.min_proposal_number = Some(requested_proposal_number);
                }
            }
            None => {
                state.0.min_proposal_number = Some(requested_proposal_number);
            }
        }
    }

    PrepareResponse {
        accepted_proposal: state.0.accepted_proposal.clone(),
    }
}

// Request type for the "accept" endpoint
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AcceptRequest {
    pub proposal: (ProposalNumber, String),
}

// Response type for the "accept" endpoint
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AcceptResponse {
    pub min_proposal_number: ProposalNumber,
}

// Logic for the "accept" endpoint
fn accept(
    request: &AcceptRequest,
    state: &mut (state::Durable, state::Volatile),
) -> AcceptResponse {
    debug!(
        "Received accept request:\n{}",
        yaml_serde::to_string(request).unwrap(), // Serialization is safe.
    );

    if state
        .0
        .min_proposal_number
        .as_ref()
        .is_none_or(|proposal_number| request.proposal.0 >= *proposal_number)
    {
        state.0.min_proposal_number = Some(request.proposal.0);
        state.0.accepted_proposal = Some(request.proposal.clone());
    }

    AcceptResponse {
        // The `unwrap` is safe since accepts must follow at least one prepare.
        min_proposal_number: state.0.min_proposal_number.unwrap(),
    }
}

// Request type for the "choose" endpoint
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ChooseRequest {
    pub value: String,
}

// Response type for the "choose" endpoint
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ChooseResponse;

// Logic for the "choose" endpoint
fn choose(
    request: &ChooseRequest,
    state: &mut (state::Durable, state::Volatile),
) -> ChooseResponse {
    if state.1.chosen_value.is_none() {
        info!("Consensus achieved.");
        println!("{}", request.value);
        io::stdout().flush().unwrap_or(());
        state.1.chosen_value = Some(request.value.clone());
    }
    ChooseResponse {}
}

// Context shared by the HTTP handlers.
#[derive(Clone)]
struct Context {
    state: Arc<RwLock<(state::Durable, state::Volatile)>>,
    data_file_path: PathBuf,
}

// Write durable state and log failures before returning an HTTP error.
async fn persist(context: &Context, state: &state::Durable) -> Result<(), StatusCode> {
    state::write(state, &context.data_file_path)
        .await
        .map_err(|error| {
            error!(
                "Unable to write state file `{}`. Reason: {error}",
                context.data_file_path.display(),
            );
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

// Persist the promise before acknowledging the prepare request.
async fn handle_prepare(
    State(context): State<Context>,
    Json(request): Json<PrepareRequest>,
) -> Result<Json<PrepareResponse>, StatusCode> {
    let mut guard = context.state.write().await;
    let response = prepare(&request, &mut guard);
    persist(&context, &guard.0).await?;
    Ok(Json(response))
}

// Persist any accepted proposal before acknowledging the accept request.
async fn handle_accept(
    State(context): State<Context>,
    Json(request): Json<AcceptRequest>,
) -> Result<Json<AcceptResponse>, StatusCode> {
    let mut guard = context.state.write().await;
    let response = accept(&request, &mut guard);
    persist(&context, &guard.0).await?;
    Ok(Json(response))
}

// Record the chosen value in volatile state.
async fn handle_choose(
    State(context): State<Context>,
    Json(request): Json<ChooseRequest>,
) -> Json<ChooseResponse> {
    let mut guard = context.state.write().await;
    Json(choose(&request, &mut guard))
}

// Summarize the durable and volatile state. Serialization is infallible for these types.
async fn summary(State(context): State<Context>) -> String {
    let state = context.state.read().await;
    let durable_state_repr = yaml_serde::to_string(&state.0).unwrap();
    let volatile_state_repr = yaml_serde::to_string(&state.1).unwrap();
    format!(
        "System operational.\n\n\
        Durable state:\n\n\
        {durable_state_repr}\n\n\
        Volatile state:\n\n\
        {volatile_state_repr}",
    )
}

// Entrypoint for the acceptor
pub async fn acceptor(
    state: Arc<RwLock<(state::Durable, state::Volatile)>>,
    data_file_path: &Path,
    address: SocketAddr,
) -> Result<(), io::Error> {
    // Register the RPC and status routes with their shared context.
    let router = Router::new()
        .route(PREPARE_ENDPOINT, post(handle_prepare))
        .route(ACCEPT_ENDPOINT, post(handle_accept))
        .route(CHOOSE_ENDPOINT, post(handle_choose))
        .route("/", get(summary))
        .route(
            "/favicon.ico",
            get(|| async { ([(CONTENT_TYPE, "image/x-icon")], FAVICON_DATA) }),
        )
        .with_state(Context {
            state,
            data_file_path: data_file_path.to_owned(),
        });

    // Bind the configured socket and announce the server before serving requests.
    let listener = TcpListener::bind(address)
        .await
        .map_err(|error| io::Error::other(format!("Unable to bind socket. Reason: {error}")))?;
    info!("Listening on http://{address}/");
    axum::serve(listener, router).await
}

#[cfg(test)]
mod tests {
    use crate::{
        acceptor::{AcceptRequest, ChooseRequest, PrepareRequest, accept, choose, prepare},
        state::{ProposalNumber, initial},
    };
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};

    #[test]
    fn prepare_initializes_min_proposal_number() {
        let mut state = initial();
        let request = PrepareRequest {
            proposal_number: Some(ProposalNumber {
                round: 0,
                proposer_address: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8080),
            }),
        };
        let response = prepare(&request, &mut state);
        assert_eq!(state.0.min_proposal_number, request.proposal_number);
        assert_eq!(response.accepted_proposal, None);
    }

    #[test]
    fn prepare_increases_min_proposal_number() {
        let mut state = initial();
        state.0.min_proposal_number = Some(ProposalNumber {
            round: 0,
            proposer_address: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8080),
        });
        let request = PrepareRequest {
            proposal_number: Some(ProposalNumber {
                round: 1,
                proposer_address: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8080),
            }),
        };
        let response = prepare(&request, &mut state);
        assert_eq!(state.0.min_proposal_number, request.proposal_number);
        assert_eq!(response.accepted_proposal, None);
    }

    #[test]
    fn prepare_does_not_decrease_min_proposal_number() {
        let mut state = initial();
        state.0.min_proposal_number = Some(ProposalNumber {
            round: 1,
            proposer_address: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8080),
        });
        let request = PrepareRequest {
            proposal_number: Some(ProposalNumber {
                round: 0,
                proposer_address: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8080),
            }),
        };
        let response = prepare(&request, &mut state);
        assert_ne!(state.0.min_proposal_number, request.proposal_number);
        assert_eq!(response.accepted_proposal, None);
    }

    #[test]
    fn prepare_returns_accepted_proposal() {
        let mut state = initial();
        let accepted_proposal = (
            ProposalNumber {
                round: 0,
                proposer_address: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8080),
            },
            "foo".to_string(),
        );
        state.0.min_proposal_number = Some(accepted_proposal.0);
        state.0.accepted_proposal = Some(accepted_proposal.clone());
        let request = PrepareRequest {
            proposal_number: Some(ProposalNumber {
                round: 1,
                proposer_address: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8080),
            }),
        };
        let response = prepare(&request, &mut state);
        assert_eq!(response.accepted_proposal, Some(accepted_proposal));
    }

    #[test]
    fn accept_success() {
        let mut state = initial();
        let proposal = (
            ProposalNumber {
                round: 0,
                proposer_address: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8080),
            },
            "foo".to_string(),
        );

        let prepare_request = PrepareRequest {
            proposal_number: Some(proposal.0),
        };
        prepare(&prepare_request, &mut state);

        let accept_request = AcceptRequest {
            proposal: proposal.clone(),
        };
        let accept_response = accept(&accept_request, &mut state);

        assert_eq!(state.0.accepted_proposal, Some(proposal.clone()));
        assert_eq!(accept_response.min_proposal_number, proposal.0);
        assert_eq!(state.0.min_proposal_number, Some(proposal.0));
    }

    #[test]
    fn accept_failure() {
        let mut state = initial();
        let proposal0 = (
            ProposalNumber {
                round: 0,
                proposer_address: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8080),
            },
            "foo".to_string(),
        );

        let proposal1 = (
            ProposalNumber {
                round: 1,
                proposer_address: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8081),
            },
            "bar".to_string(),
        );

        let prepare_request1 = PrepareRequest {
            proposal_number: Some(proposal0.0),
        };
        prepare(&prepare_request1, &mut state);

        let prepare_request2 = PrepareRequest {
            proposal_number: Some(proposal1.0),
        };
        prepare(&prepare_request2, &mut state);

        let accept_request = AcceptRequest {
            proposal: proposal0,
        };
        let accept_response = accept(&accept_request, &mut state);

        assert_eq!(state.0.accepted_proposal, None);
        assert_eq!(accept_response.min_proposal_number, proposal1.0);
        assert_eq!(state.0.min_proposal_number, Some(proposal1.0));
    }

    #[test]
    fn choose_updates_state() {
        let mut state = initial();
        let request = ChooseRequest {
            value: "foo".to_string(),
        };
        choose(&request, &mut state);
        assert_eq!(state.1.chosen_value, Some(request.value));
    }
}
