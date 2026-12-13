# Hypertensor Blockchain

Hypertensor is a blockchain for AI application subnets. Subnet applications run
workloads and score nodes off-chain. The Network pallet manages registration,
staking, delegation, consensus and reward distribution on-chain. Each subnet
uses either **Attestation** or **Matrix** consensus.

The chain is built on the Polkadot SDK and uses nominated proof of stake (NPoS).
Staking elections select the chain validators, BABE produces blocks, and GRANDPA
finalizes them. Chain validators and subnet validators have separate roles.

[Revive](runtime/src/configs/revive.rs) runs EVM contracts and RISC-V contracts
compiled for [PolkaVM](https://github.com/paritytech/polkavm). Both use native
TENSOR balances. Native accounts use 32-byte IDs and SS58 addresses with prefix
42. Users can sign contract calls with sr25519 keys or use Ethereum accounts
through the `eth-rpc` adapter.

## Subnet consensus

The owner chooses the consensus mechanism when registering a subnet. The choice
is permanent. Both mechanisms require at least three admitted nodes by default.

| Mechanism | How a round works | Validator identities required | Default node cap |
| --- | --- | --- | --- |
| Attestation | An elected node proposes scores. Other eligible nodes verify the proposal and attest. | At least three | 256 |
| [Matrix](pallets/network/src/consensus/matrix/README.md) | Eligible nodes commit to peer scores, then reveal them. Rewards reflect how peers scored each node and how accurately it scored others. | One can own all nodes | 128 |

Both mechanisms use the validator's delegate stake to weight each node's votes.
By default, the first node gets 100% of the validator's allocation and each
additional node starts at 0%. Removing a node leaves its allocation unused.
The other nodes keep their percentages, even if they all have zero weight.
Check `network_getValidatorNodeAllocations` before the round opens.
To reallocate, the validator coldkey signs `set_validator_node_delegate_stake_weights`
with every owned node on existing subnets, including queued nodes. Each update
must total 100%. Open rounds keep their original voting weights.

## Build and run

Install Rust through `rustup` and the native compiler, Clang/libclang, OpenSSL,
pkg-config, and Protobuf dependencies in the [build environment guide](docs/rust-setup.md).
The repository pins Rust 1.93.0 and the `wasm32v1-none` target in
[rust-toolchain.toml](rust-toolchain.toml); rustup selects the toolchain automatically.

From the repository root:

```sh
rustup show
cargo build --release --locked --features fast-runtime
./target/release/hypertensor-node --dev --base-path /tmp/hypertensor-network-dev
```

The `--dev` preset starts a single validator using Alice, who is also the sudo
account. Alice, Bob, Charlie, Dave, Eve, Ferdie, and their `//stash` accounts are
funded from public SDK development seeds. Use this preset for disposable local
development.

HTTP and WebSocket RPC share port 9944. With the node running, query its latest
block from another terminal using `curl`:

```sh
curl --fail --silent --show-error http://127.0.0.1:9944 \
  -H 'Content-Type: application/json' \
  --data '{"jsonrpc":"2.0","id":1,"method":"chain_getHeader","params":[]}'
```

Repeat after several seconds. An increasing hexadecimal `result.number` confirms
block production; the target block time is six seconds. Native system,
transaction-payment, and [network queries](pallets/network/rpc/API.md) are available.
Submit application calls through runtime metadata using native SDK tooling.

## Build profiles

| Build | Network epoch | EVM chain ID | Validator session / staking era |
| --- | --- | --- | --- |
| Default (no profile feature) | 20 blocks | 1337 | Four hours / one day |
| `--features fast-runtime` | 20 blocks | 1337 | Two minutes / six minutes |
| `--features production` | Set before launch | Set before launch | Four hours / one day |

Times assume six-second blocks. Network epochs govern subnet consensus.
Validator sessions and staking eras govern block production and NPoS staking.

The default build uses development network settings despite its longer staking
timings. `fast-runtime` is for disposable networks and cannot be combined with
`production`. Choose the profile before generating genesis. Use a fresh chain
specification and database when switching profiles.

## Reading a subnet round

Each subnet has a slot offset. Use `network_getSubnetEpochStatus` to find its
current epoch and `network_getSubnetInfo` to identify its mechanism.

- For **Attestation**, call [`network_getConsensusRound`](pallets/network/rpc/API.md)
  to see the elected node, proposal and attestations.
- For **Matrix**, use [runtime metadata](pallets/network/rpc/API.md#matrix-consensus)
  to query `MatrixRounds` for the roster and commit/reveal boundaries,
  `MatrixRows` for revealed scores and `MatrixResults` for the outcome and reward
  weights. Read all records at the same finalized block hash.

## Chain specifications

The bundled presets are `dev` (Alice) and `local` (Alice and Bob), both intended
for disposable networks. See the [validator guide](docs/validators.md) to run the
two-validator local network.

Generate a local specification from the development runtime built above:

```sh
./target/release/hypertensor-node build-spec --chain local \
  --disable-default-bootnode > localSpec.json
```

### Launch profile

For a public network, set `PRODUCTION_BLOCKS_PER_EPOCH` and `PRODUCTION_CHAIN_ID`
in [runtime/src/lib.rs](runtime/src/lib.rs), then build the node with the production
runtime embedded:

```sh
cargo build --release --locked -p hypertensor-node --features production
```

The production build fails until both values are configured. They are fixed for
the life of the chain. Create a reviewed JSON specification with the production
runtime, operator-controlled keys, allocations, and validator counts, then run
with `--chain <SPEC.json>`. Genesis balances must total the
[configured starting supply](runtime/src/tokenomics/mod.rs), currently
50,000,000 TENSOR. Fund additional accounts from that allocation.

### Deployment decisions

Review the [production operations guide](docs/production-review.md) for genesis
key requirements, Ethereum replay protection, slashing timing, scheduler limits,
and attestation inclusion under congestion.

## Documentation

| Task | Guide |
| --- | --- |
| Prepare the build environment | [Rust and native dependencies](docs/rust-setup.md) |
| Operate chain validators or nominate | [Validators and nominators](docs/validators.md) |
| Build and operate a subnet | [Network pallet guide](AGENTS.md) |
| Implement Matrix scoring and commit/reveal | [Matrix protocol](pallets/network/src/consensus/matrix/README.md) |
| Query subnets, nodes, and consensus | [Network RPC API](pallets/network/rpc/API.md) |
| Call contracts with native accounts | [Native contract examples](native-examples/README.md) |
| Call contracts with Ethereum accounts | [Hardhat examples](ethereum-examples/README.md) (requires an Ethereum RPC adapter) |
| Test ERC-20, ERC-2612 and ERC-721 on a disposable chain | [Ethereum integration tests](ethereum-tests/README.md) |
| Access the Network pallet from contracts | [Network precompiles](precompiles/network/README.md) |
| Inspect runtime configuration and run tests | [Runtime source and tests](runtime/README.md) |
| Prepare and operate a public network | [Production operations](docs/production-review.md) |
