//! The bots of a measurement: several in one program, and all of them in the scene.

mod common;

use std::process::Stdio;

use common::{PATIENCE, config, write_content};
use server::{SHIPPED, ServerConfig, TestHooks};
use tempfile::TempDir;
use tokio::process::Command;
use tokio::time::timeout;

#[tokio::test(flavor = "multi_thread")]
async fn several_bots_get_into_the_scene() {
    let dir = TempDir::new().unwrap();
    write_content(SHIPPED, dir.path(), &[]);
    let config = ServerConfig {
        bench: true,
        ..config(dir.path(), TestHooks::default())
    };
    let server = server::start(config).await.unwrap();
    let url = format!("ws://{}/ws", server.addr);
    let bots = Command::new(env!("CARGO_BIN_EXE_bot"))
        .args(["--url", &url, "--count", "3", "--arena", "--secs", "8"])
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .output();
    let output = timeout(PATIENCE, bots)
        .await
        .expect("the bots end")
        .unwrap();
    assert!(output.status.success(), "{output:?}");

    let told = String::from_utf8(output.stdout).unwrap();
    let most = told.lines().map(|line| {
        let (_, rest) = line.split_once("most_bullets: ").expect("a number");
        rest.split(' ').next().unwrap().parse().unwrap()
    });
    let most: Vec<usize> = most.collect();
    // In the town there are only their own, and they do not shoot there.
    assert!(
        most.len() == 3 && most.iter().all(|most| *most > 500),
        "{told}"
    );
    server.shutdown().await;
}
