use serde::{Deserialize, Serialize};
use std::{
    cmp::Ordering,
    fs::create_dir_all,
    io::{self, Write},
    net::SocketAddr,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;
use tokio::{fs::File, io::AsyncReadExt, task::spawn_blocking};

// A representation of a proposal number
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProposalNumber {
    pub round: u64,
    pub proposer_address: SocketAddr,
}

// We implement a custom ordering to ensure that round number takes precedence over proposer.
impl Ord for ProposalNumber {
    fn cmp(&self, other: &Self) -> Ordering {
        if self.round == other.round {
            self.proposer_address.cmp(&other.proposer_address)
        } else {
            self.round.cmp(&other.round)
        }
    }
}

// `Ord` requires `PartialOrd`.
impl PartialOrd for ProposalNumber {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

// The part of the program's state that needs to be persisted
#[derive(Deserialize, Serialize)]
pub struct Durable {
    pub next_round: u64,
    pub min_proposal_number: Option<ProposalNumber>,
    pub accepted_proposal: Option<(ProposalNumber, String)>,
}

// The part of the program's state that doesn't need to be persisted
#[derive(Serialize)]
pub struct Volatile {
    pub chosen_value: Option<String>,
}

// Return the state in which the program starts.
pub fn initial() -> (Durable, Volatile) {
    (
        Durable {
            next_round: 0,
            min_proposal_number: None,
            accepted_proposal: None,
        },
        Volatile { chosen_value: None },
    )
}

// Write the state to a file atomically, so a crash leaves either the old state or the new state.
pub async fn write(state: &Durable, path: &Path) -> io::Result<()> {
    // The `unwrap` is safe because serialization should never fail.
    let payload = serde_json::to_vec(&state).unwrap();

    // These file operations block, so they run off the async runtime's worker threads.
    let path = path.to_owned();
    spawn_blocking(move || {
        // Determine the state file's directory, where an empty path refers to the working
        // directory. The `unwrap` is safe due to [ref:data_file_path_has_parent].
        let non_empty = |directory: &Path| {
            if directory.as_os_str().is_empty() {
                PathBuf::from(".")
            } else {
                directory.to_owned()
            }
        };
        let parent = non_empty(path.parent().unwrap());

        // Find the directories to sync after the state file is replaced: the state file's
        // directory, which the rename changes, and each directory that gains an entry when a
        // missing descendant is created. This stops at the first ancestor that already exists.
        let mut directories_to_sync = vec![parent.clone()];
        let mut directory = parent.clone();
        while !directory.exists() {
            let Some(ancestor) = directory.parent() else {
                break;
            };
            directory = non_empty(ancestor);
            directories_to_sync.push(directory.clone());
        }

        // Create the missing directories, then durably write a temporary file and rename it over
        // the state file.
        create_dir_all(&parent)?;
        let mut temp_file = NamedTempFile::new_in(&parent)?;
        temp_file.write_all(&payload)?;
        temp_file.as_file().sync_all()?;
        temp_file.persist(path)?;

        // Sync the directories so the new directory entries and the rename survive a power loss.
        // Windows can't open a directory with `File::open`, so this only happens on Unix.
        #[cfg(unix)]
        for directory in directories_to_sync {
            std::fs::File::open(directory)?.sync_all()?;
        }

        Ok(())
    })
    .await?
}

// Read the state from a file.
pub async fn read(path: &Path) -> io::Result<Durable> {
    // Read the file into a buffer.
    let mut file = File::open(path).await?;
    let mut contents = vec![];
    file.read_to_end(&mut contents).await?;

    // Deserialize the data.
    serde_json::from_slice(&contents).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "Error loading state file `{}`. Reason: {}",
                path.display(),
                error,
            ),
        )
    })
}

#[cfg(test)]
mod tests {
    use crate::state::{ProposalNumber, initial, read, write};
    use std::{
        fs::read_dir,
        io,
        net::{IpAddr, Ipv4Addr, SocketAddr},
    };
    use tempfile::tempdir;

    #[tokio::test]
    async fn write_replaces_state_without_leaving_temporary_files() -> io::Result<()> {
        // Place the state file in a directory that doesn't exist yet.
        let directory = tempdir()?;
        let path = directory.path().join("data").join("state");
        let (mut state, _) = initial();

        // Create the state file, then replace it.
        write(&state, &path).await?;
        state.next_round = 42;
        write(&state, &path).await?;

        // Only the latest state remains, and the temporary files are gone.
        assert_eq!(read(&path).await?.next_round, 42);
        assert_eq!(read_dir(path.parent().unwrap())?.count(), 1);

        Ok(())
    }

    #[test]
    fn proposal_ord_round() {
        let pn0 = ProposalNumber {
            round: 0,
            proposer_address: SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2)), 8081),
        };

        let pn1 = ProposalNumber {
            round: 1,
            proposer_address: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8080),
        };

        assert!(pn1 > pn0);
    }

    #[test]
    fn proposal_ord_proposer_ip() {
        let pn0 = ProposalNumber {
            round: 0,
            proposer_address: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8081),
        };

        let pn1 = ProposalNumber {
            round: 0,
            proposer_address: SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2)), 8080),
        };

        assert!(pn1 > pn0);
    }

    #[test]
    fn proposal_ord_proposer_port() {
        let pn0 = ProposalNumber {
            round: 0,
            proposer_address: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8080),
        };

        let pn1 = ProposalNumber {
            round: 0,
            proposer_address: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8081),
        };

        assert!(pn1 > pn0);
    }
}
