mod backend;
mod cli;
mod model;
mod output;
mod select;
mod tui;

fn main() {
    std::process::exit(cli::main_entry());
}
