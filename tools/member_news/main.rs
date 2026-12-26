//! #570 isolated stdin/stdout member news fixture. No listener.
mod adapter;

fn main() {
    adapter::run().unwrap();
}
