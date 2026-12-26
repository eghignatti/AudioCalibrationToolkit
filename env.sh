# Da usare con: source env.sh  (tiene dipendenze e cache di cargo dentro il progetto)
export CARGO_HOME="$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")" && pwd)/.cargo-home"
