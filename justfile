# Cargo and npm run in throwaway containers: dependency code (build scripts, proc macros, npm packages) never runs on
# the host, and outside `fetch` and `npm-ci` it runs without network on a read-only source tree.

rust_base := "docker.io/library/rust:1-trixie"
rust := "localhost/slop-evaluate-school-rust"
node := "docker.io/library/node:24-trixie-slim"
cargo_volumes := "-v slop-evaluate-school-cargo:/usr/local/cargo/registry -v slop-evaluate-school-target:/target -e CARGO_TARGET_DIR=/target -e CARGO_BUILD_JOBS=8"

# The Rust image with clippy and rustfmt.
image:
    printf 'FROM {{rust_base}}\nRUN rustup component add clippy rustfmt\n' | podman build -q -t {{rust}} -

# Cargo with network and a writable tree: add, update, fetch.
fetch *args="fetch":
    nice -n 19 podman run --rm {{cargo_volumes}} -v {{justfile_directory()}}:/src:Z -w /src {{rust}} cargo {{args}}

# Cargo offline on a read-only tree: build, test, clippy.
cargo *args:
    nice -n 19 podman run --rm --network none {{cargo_volumes}} -e CARGO_NET_OFFLINE=true -v {{justfile_directory()}}:/src:ro,Z -w /src {{rust}} cargo {{args}}

# Cargo offline with a writable tree, for `fmt`.
cargo-rw *args:
    nice -n 19 podman run --rm --network none {{cargo_volumes}} -e CARGO_NET_OFFLINE=true -v {{justfile_directory()}}:/src:Z -w /src {{rust}} cargo {{args}}

test *args: (cargo "test" args)

check: (cargo "clippy" "--workspace" "--all-targets" "--" "-D" "warnings") (cargo "fmt" "--all" "--check") (cargo "test" "--workspace")

npm-ci:
    nice -n 19 podman run --rm -v slop-evaluate-school-node-modules:/src/web/node_modules -v {{justfile_directory()}}/frontend/web:/src/web:Z -w /src/web {{node}} npm ci --ignore-scripts --no-audit --no-fund

web-build:
    mkdir -p frontend/web/dist frontend/web/node_modules
    nice -n 19 podman run --rm --network none -v slop-evaluate-school-node-modules:/src/web/node_modules -v {{justfile_directory()}}/frontend/web:/src/web:ro,Z -v {{justfile_directory()}}/frontend/web/dist:/src/web/dist:Z -w /src/web {{node}} npm run build

# The production image, at idle priority on at most 8 cores.
container tag="localhost/school":
    nice -n 19 podman build --cpuset-cpus 0-7 -t {{tag}} .
