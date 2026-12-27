use std::io::{Cursor, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use mixora_plugin::{PluginError, install, read_all, remove, update};
use serde_json::{Value, json};
use zip::write::SimpleFileOptions;

fn folder(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("store-{name}"));
    let _ = std::fs::remove_dir_all(&folder);
    folder
}

fn manifest(id: &str, version: &str) -> Value {
    json!({
        "mixora_plugin": 1, "id": id, "name": "Pack", "version": version,
        "scripts": [{"name": "Count", "file": "count.lua"}],
    })
}

fn zip(files: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, text) in files {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// A plugin in a folder of its own, as when a folder is compressed.
fn pack(manifest: &Value) -> Vec<u8> {
    zip(&[
        ("pack/plugin.json", &manifest.to_string()),
        ("pack/count.lua", "-- count"),
        ("__MACOSX/pack/._plugin.json", "x"),
    ])
}

/// A web server that answers everything with what is in the box.
fn serve() -> (String, Arc<Mutex<Vec<u8>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/pack.zip", listener.local_addr().unwrap());
    let content = Arc::new(Mutex::new(Vec::new()));
    let served = content.clone();
    std::thread::spawn(move || {
        for client in listener.incoming() {
            let mut client = client.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                let mut byte = [0];
                if client.read(&mut byte).unwrap_or(0) == 0 {
                    break;
                }
                request.push(byte[0]);
            }
            let body = served.lock().unwrap().clone();
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = client.write_all(head.as_bytes());
            let _ = client.write_all(&body);
        }
    });
    (address, content)
}

fn versions(folder: &Path) -> Vec<String> {
    let (plugins, broken) = read_all(folder);
    assert!(broken.is_empty(), "{broken:?}");
    plugins.into_iter().map(|p| p.about.version).collect()
}

/// Nothing half done stays behind.
fn names(folder: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(folder).unwrap().flatten();
    let names = entries.map(|entry| entry.file_name().into_string().unwrap());
    let mut names: Vec<_> = names.collect();
    names.sort();
    names
}

#[test]
fn a_file_is_installed_replaced_and_removed() {
    let folder = folder("file");
    let file = folder.with_extension("zip");
    let file = file.to_str().unwrap();
    std::fs::write(file, pack(&manifest("pack", "1.0"))).unwrap();
    assert_eq!(install(&folder, file).unwrap().version, "1.0");
    assert_eq!(names(&folder), ["pack"]);
    assert_eq!(versions(&folder), ["1.0"]);

    // Without a folder in the zip file, and into the folder that the plugin has here.
    std::fs::rename(folder.join("pack"), folder.join("mine")).unwrap();
    let new = manifest("pack", "2.0").to_string();
    let new = zip(&[("plugin.json", &new), ("count.lua", "-- new")]);
    std::fs::write(file, new).unwrap();
    assert_eq!(install(&folder, file).unwrap().version, "2.0");
    assert_eq!(names(&folder), ["mine"]);
    assert_eq!(read_all(&folder).0[0].scripts[0].code, "-- new");

    std::fs::create_dir(folder.join("broken")).unwrap();
    remove(&folder, "broken").unwrap();
    for wrong in ["broken", "..", "", "mine"] {
        let error = remove(&folder, wrong);
        assert!(matches!(error, Err(PluginError::Unknown)), "{wrong}");
    }
    remove(&folder, "pack").unwrap();
    assert_eq!(names(&folder), [""; 0]);
}

#[test]
fn a_newer_version_is_fetched() {
    let folder = folder("web");
    let (address, content) = serve();
    let version = |id: &str, version: &str| {
        let mut manifest = manifest(id, version);
        manifest["update"] = address.as_str().into();
        *content.lock().unwrap() = pack(&manifest);
    };
    version("pack", "1.0");
    install(&folder, &address).unwrap();
    assert_eq!(update(&folder, "pack").unwrap(), None);
    version("pack", "1.1");
    let about = update(&folder, "pack").unwrap().unwrap();
    assert_eq!(about.version, "1.1");
    assert_eq!(versions(&folder), ["1.1"]);

    version("other", "2.0");
    let error = update(&folder, "pack").unwrap_err();
    assert!(error.to_string().contains("another plugin"), "{error}");
    *content.lock().unwrap() = b"<html>Not found</html>".to_vec();
    assert!(update(&folder, "pack").is_err());
    let error = update(&folder, "other");
    assert!(matches!(error, Err(PluginError::Unknown)));
    assert_eq!(versions(&folder), ["1.1"]);
    assert_eq!(names(&folder), ["pack"]);
}

#[test]
fn a_bad_package_changes_nothing() {
    let folder = folder("bad");
    let file = folder.with_extension("zip");
    let from = file.to_str().unwrap();
    std::fs::write(&file, pack(&manifest("pack", "1.0"))).unwrap();
    install(&folder, from).unwrap();

    let good = manifest("pack", "2.0").to_string();
    let good = good.as_str();
    let mut link = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default();
    link.add_symlink("count.lua", "/etc/hosts", options)
        .unwrap();
    let link = link.finish().unwrap().into_inner();
    let many: Vec<_> = (0..2001).map(|n| format!("{n}.txt")).collect();
    let many: Vec<_> = many.iter().map(|name| (name.as_str(), "")).collect();
    for (package, expected) in [
        (b"not a zip file".to_vec(), "not a zip file"),
        (zip(&[("../out.txt", "x")]), "outside its folder"),
        (link, "outside its folder"),
        (zip(&many), "too many files"),
        (zip(&[("readme.txt", "x")]), "no plugin.json"),
        (
            zip(&[("a/plugin.json", good), ("b/plugin.json", good)]),
            "more than one plugin",
        ),
        (zip(&[("plugin.json", good)]), "count.lua"),
    ] {
        std::fs::write(&file, package).unwrap();
        let error = install(&folder, from).unwrap_err().to_string();
        assert!(error.contains(expected), "{expected}: {error}");
        assert_eq!(names(&folder), ["pack"]);
        assert_eq!(versions(&folder), ["1.0"]);
    }
    assert!(!folder.with_file_name("out.txt").exists());

    std::fs::create_dir(folder.join("taken")).unwrap();
    std::fs::write(&file, pack(&manifest("taken", "1.0"))).unwrap();
    let error = install(&folder, from).unwrap_err().to_string();
    assert!(error.contains("in its way"), "{error}");
}

#[test]
fn addresses_have_to_be_safe() {
    let folder = folder("address");
    for address in [
        "http://example.org/pack.zip",
        "http://127.0.0.1:80@example.org/pack.zip",
        "http://localhost.example.org/pack.zip",
        "file:///etc/hosts",
        "ftp://127.0.0.1/pack.zip",
    ] {
        let error = install(&folder, address).unwrap_err().to_string();
        assert!(error.contains("https://"), "{address}: {error}");
        let mut manifest = manifest("pack", "1.0");
        manifest["update"] = address.into();
        let file = folder.with_extension("zip");
        std::fs::write(&file, pack(&manifest)).unwrap();
        let error = install(&folder, file.to_str().unwrap());
        assert!(matches!(error, Err(PluginError::Invalid(_))), "{address}");
    }
}
