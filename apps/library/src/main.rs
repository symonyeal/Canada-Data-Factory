//! The `canada` command; see [`canada_data::cli`].
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(canada_data::cli::main(
        &a,
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    ));
}
