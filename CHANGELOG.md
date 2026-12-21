# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [2.0.1] - 2026-12-21

### Added

- Paxos now ships a manual page. The installation script installs it automatically on Linux and macOS.

## [2.0.0] - 2026-12-12

### Changed

- Paxos now uses Axum to serve HTTP requests and Reqwest to send RPCs to peers. Upgrade all nodes together because the new server requires a JSON content type for RPC requests.
- RPC request bodies are now limited to 2 MiB.

## [1.1.1] - 2026-11-30

### Fixed
- Each node now writes its state file atomically and syncs the directories involved, so a crash, termination, or power loss during a write can no longer leave an empty or partial state file or lose an acknowledged promise.

### Changed
- `paxos --version` now prints the program's proper name, `Paxos`.
- The installation script now installs the latest release by default.
- Dependencies and development tooling have been updated.

## [1.1.0] - 2026-04-05

### Fixed
- The installation script now handles SELinux correctly and no longer redirects some output incorrectly.

### Changed
- The proposer now sleeps for a random duration before retrying.
- Some follow-up fixes have been made after the upgrade to Hyper.
- Dependencies and development tooling have been updated.

## [1.0.8] - 2023-07-01

### Changed
- RPC retry delays have been reduced, and the sleep between Paxos rounds has been removed entirely.

## [1.0.7] - 2023-07-01

### Changed
- Even if there's no value to propose, the proposer is run periodically to learn if a value was chosen and let the other nodes know about it.

## [1.0.6] - 2023-07-01

### Changed
- The output is now less verbose.

## [1.0.5] - 2023-06-29

### Changed
- For efficiency, proposers now use the round from the minimum proposal number returned by the `accept` endpoint to update their own round counter.

## [1.0.4] - 2023-06-29

### Added
- Paxos supports a new platform: Windows on AArch64.

## [1.0.3] - 2023-06-02

### Added
- Paxos supports a new platform: musl Linux on AArch64.

## [1.0.2] - 2023-05-23

### Added
- Paxos supports a new platform: GNU Linux on AArch64.

## [1.0.1] - 2023-05-13

### Added
- Paxos supports a new platform: macOS on Apple silicon.

## [1.0.0] - 2021-06-20

### Added
- Initial release.
