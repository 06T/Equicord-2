use std::collections::BTreeSet;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{Value, json};

use super::natives;
use crate::patches::auto_zipper::{ZipDirectory, crc32};

const LIMIT: u64 = 1 << 30;

struct Download {
    name: String,
    count: usize,
    length: u64,
}

fn collect<R: Read>(
    output: &mut (impl Write + Seek),
    message: u64,
    files: &[Value],
    mut remaining: u64,
    mut fetch: impl FnMut(&str) -> Option<R>,
) -> io::Result<Download> {
    let mut directory = ZipDirectory::default();
    let mut used = BTreeSet::new();
    let mut result = Download {
        name: String::new(),
        count: 0,
        length: 0,
    };
    let mut end = 0;
    let mut buffer = vec![0; 64 * 1024];
    'files: for file in files {
        let Some(urls) = file["urls"].as_array() else { continue };
        let raw = natives::sanitize_download_filename(file["name"].as_str().unwrap_or("download"));
        let (stem, ext) = raw.split_at(raw.rfind('.').unwrap_or(raw.len()));
        let mut name = raw.clone();
        let mut suffix = 1;
        while !used.insert(name.to_lowercase()) {
            name = format!("{stem}_{suffix}{ext}");
            suffix += 1;
        }
        let start = end + ZipDirectory::LOCAL_HEADER_SIZE + name.len() as u64;
        for url in urls.iter().take(2).filter_map(Value::as_str) {
            if !attachment_url(url) {
                continue;
            }
            let Some(mut reader) = fetch(url) else { continue };
            output.seek(SeekFrom::Start(start))?;
            let mut size = 0;
            let mut crc = 0;
            while let Ok(n) = reader.read(&mut buffer) {
                if n == 0 {
                    output.seek(SeekFrom::Start(end))?;
                    output.write_all(&directory.entry(&name, end as u32, crc, size as u32, None))?;
                    end = start + size;
                    result.count += 1;
                    result.name = name;
                    result.length = size;
                    remaining -= size;
                    continue 'files;
                }
                size += n as u64;
                if size > remaining {
                    return Err(io::Error::other("Attachments exceed 1 GiB"));
                }
                crc = crc32(crc, &buffer[..n]);
                output.write_all(&buffer[..n])?;
            }
        }
    }
    if result.count == 0 {
        return Err(io::Error::other("Could not download any attachments"));
    }
    if result.count > 1 {
        output.seek(SeekFrom::Start(end))?;
        output.write_all(&directory.finish(end as u32))?;
        result.length = output.stream_position()?;
        result.name = format!("attachments-{message}.zip");
        output.rewind()?;
    } else {
        output.seek(SeekFrom::Start(end - result.length))?;
    }
    Ok(result)
}

pub(super) fn temporary_file() -> io::Result<File> {
    let mut random = [0; 16];
    getrandom::fill(&mut random).map_err(|e| io::Error::other(e.to_string()))?;
    let path = std::env::temp_dir().join(format!("equicord-{:032x}", u128::from_le_bytes(random)));
    let mut options = File::options();
    options.create_new(true).read(true).write(true);
    #[cfg(windows)]
    {
        const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
        std::os::windows::fs::OpenOptionsExt::custom_flags(&mut options, FILE_FLAG_DELETE_ON_CLOSE);
    }
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let spool = options.open(&path)?;
    #[cfg(unix)]
    std::fs::remove_file(path)?;
    Ok(spool)
}

fn attachment_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .proxy(None)
        .timeout_global(Some(Duration::from_secs(600)))
        .build()
        .into()
}

fn attachment_url(url: &str) -> bool {
    matches!(
        crate::api::fetch::origin(url).as_deref(),
        Ok("https://cdn.discordapp.com" | "https://media.discordapp.net")
    )
}

fn attachment_name(url: &str, hint: Option<&str>) -> Option<String> {
    if !attachment_url(url) {
        return None;
    }
    if let Some(name) = hint.filter(|s| !s.trim().is_empty()) {
        return Some(natives::sanitize_download_filename(name));
    }
    let path = url.split(['?', '#']).next()?;
    let mut rest = path.split_once("://")?.1.rsplit_once('/').map_or("", |(_, name)| name);
    let mut bytes = Vec::with_capacity(rest.len());
    while let Some((part, suffix)) = rest.split_once('%') {
        bytes.extend_from_slice(part.as_bytes());
        if let Some(hex) = suffix.get(..2)
            && hex.as_bytes()[0].is_ascii_hexdigit()
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            bytes.push(byte);
            rest = &suffix[2..];
        } else {
            bytes.push(b'%');
            rest = suffix;
        }
    }
    bytes.extend_from_slice(rest.as_bytes());
    Some(natives::sanitize_download_filename(&String::from_utf8_lossy(&bytes)))
}

fn write_download(spool: File, length: u64, path: &Path) -> io::Result<()> {
    if io::copy(&mut spool.take(length), &mut File::create(path)?)? != length {
        return Err(io::Error::other("Incomplete attachment download"));
    }
    Ok(())
}

fn save_attachment(mut reader: impl Read, path: &Path) -> io::Result<()> {
    let mut spool = temporary_file()?;
    let length = io::copy(&mut reader, &mut spool)?;
    spool.rewind()?;
    write_download(spool, length, path)
}

pub(super) fn download_attachment(args: &Value) -> Result<Value, String> {
    let Some(url) = args[0].as_str() else {
        return Ok(Value::Bool(false));
    };
    let Some(name) = attachment_name(url, args[1].as_str()) else {
        return Ok(Value::Bool(false));
    };
    let url = url.to_owned();
    std::thread::Builder::new()
        .spawn(move || {
            let Some(path) = crate::components::settings::tabs::backup_restore::save_path(&name) else {
                return;
            };
            let response = attachment_agent().get(&url).call();
            let Some(response) = response.ok().filter(|r| r.status().as_u16() == 200) else {
                let _ = natives::call("openExternal", &json!([url]));
                return;
            };
            if let Err(err) = save_attachment(response.into_body().into_reader(), &path) {
                let _ = natives::call(
                    "showToast",
                    &json!([format!("Could not save {name}: {err}"), "critical"]),
                );
            }
        })
        .map_err(|_| "Could not start attachment download".to_owned())?;
    Ok(Value::Bool(true))
}

fn save(message: u64, files: &[Value]) -> io::Result<Option<usize>> {
    let mut spool = temporary_file()?;
    let agent = attachment_agent();
    let result = collect(&mut spool, message, files, LIMIT, |url| {
        let response = agent.get(url).call().ok()?;
        (response.status().as_u16() == 200).then(|| response.into_body().into_reader())
    })?;
    let Some(path) = crate::components::settings::tabs::backup_restore::save_path(&result.name) else {
        return Ok(None);
    };
    write_download(spool, result.length, &path)?;
    Ok(Some(result.count))
}

pub(super) fn download(args: &Value) -> Result<Value, String> {
    static ACTIVE: AtomicBool = AtomicBool::new(false);
    let message = args[0]
        .as_str()
        .and_then(|s| s.parse::<u64>().ok())
        .ok_or("Invalid message ID")?;
    let files = args[1]
        .as_array()
        .filter(|files| (1..=100).contains(&files.len()))
        .ok_or("Invalid attachments")?;
    if ACTIVE.swap(true, Ordering::AcqRel) {
        return Ok(Value::Bool(false));
    }
    let files = files.clone();
    if std::thread::Builder::new()
        .spawn(move || {
            let result = save(message, &files);
            ACTIVE.store(false, Ordering::Release);
            let total = files.len();
            let toast = match result {
                Ok(None) => return,
                Ok(Some(n)) if n < total => json!([
                    format!("Saved {n} of {total} attachments. {} failed.", total - n),
                    "critical"
                ]),
                Ok(Some(1)) => json!(["Saved 1 attachment.", "success"]),
                Ok(Some(n)) => json!([format!("Saved {n} attachments."), "success"]),
                Err(error) => json!([error.to_string(), "critical"]),
            };
            let _ = natives::call("showToast", &toast);
        })
        .is_err()
    {
        ACTIVE.store(false, Ordering::Release);
        return Err("Could not start attachment download".to_owned());
    }
    Ok(Value::Bool(true))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn direct_file_download_checks_the_origin_and_decodes_only_the_filename() {
        for url in [
            "http://cdn.discordapp.com/a",
            "https://media.discordapp.net.example.org/a",
            "https://cdn.discordapp.com@other.example/a",
            "https://other.example@cdn.discordapp.com/a",
            "https://cdn.discordapp.com:9999/a",
            "file:///tmp/a",
        ] {
            assert_eq!(attachment_name(url, Some("valid.txt")), None);
        }
        for (url, hint, expected) in [
            (
                "https://cdn.discordapp.com/attachments/1/2/a%20b%2B%E2%9C%93.txt?ex=2&hm=/ignored",
                None,
                "a b+✓.txt",
            ),
            (
                "https://media.discordapp.net/attachments/1/2/a.txt",
                Some("../real.txt"),
                "real.txt",
            ),
            ("https://cdn.discordapp.com/..%2F..%5Cname.txt", None, "name.txt"),
            ("https://cdn.discordapp.com/100%real.txt", None, "100%real.txt"),
            ("https://cdn.discordapp.com/100%+1.txt", None, "100%+1.txt"),
            ("https://cdn.discordapp.com/", None, "download"),
        ] {
            assert_eq!(attachment_name(url, hint).as_deref(), Some(expected));
        }
    }

    #[test]
    fn direct_file_download_waits_for_the_full_response_before_replacing_a_file() {
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::ErrorKind::UnexpectedEof.into())
            }
        }
        let path = std::env::temp_dir().join(format!("eq-attachment-{}", std::process::id()));
        File::create_new(&path).unwrap().write_all(b"original").unwrap();
        assert!(save_attachment(b"part".as_slice().chain(Broken), &path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"original");
        save_attachment(b"new".as_slice(), &path).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn stores_distinct_flat_names_and_a_directory_for_successful_files() {
        let files = [
            json!({"name":"../a.txt","urls":["https://media.discordapp.net/one"]}),
            json!({"name":"b.txt","urls":["https://cdn.discordapp.com.example.org/two"]}),
            json!({"name":"A.txt","urls":["https://media.discordapp.net/bad","https://cdn.discordapp.com/three"]}),
        ];
        let mut output = Cursor::new(Vec::new());
        let result = collect(&mut output, 42, &files, 11, |url| match url {
            "https://media.discordapp.net/one" => Some(&b"123456789"[..]),
            "https://media.discordapp.net/bad" => None,
            "https://cdn.discordapp.com/three" => Some(&b"hi"[..]),
            _ => panic!("unexpected request"),
        })
        .unwrap();
        assert_eq!(result.count, 2);
        assert_eq!(result.name, "attachments-42.zip");
        assert_eq!(output.position(), 0);
        let data = output.into_inner();
        assert_eq!(result.length, data.len() as u64);
        assert_eq!(&data[14..18], &0xcbf43926u32.to_le_bytes());
        assert_eq!(&data[30..44], b"a.txt123456789");
        assert_eq!(&data[74..83], b"A_1.txthi");
        assert_eq!(&data[83..87], b"PK\x01\x02");
        assert_eq!(&data[134 + 42..134 + 46], &44u32.to_le_bytes());
        assert_eq!(&data[data.len() - 6..data.len() - 2], &83u32.to_le_bytes());
    }

    #[test]
    fn a_single_success_is_saved_without_zip_headers_across_chunks() {
        let files = [
            json!({"name":"../file.bin","urls":["https://cdn.discordapp.com/file"]}),
            json!({"name":"missing","urls":[]}),
        ];
        let mut output = temporary_file().unwrap();
        let size = (32 << 20) + 1;
        let result = collect(&mut output, 42, &files, LIMIT, |_| Some(io::repeat(7).take(size))).unwrap();
        assert_eq!(result.name, "file.bin");
        assert_eq!(result.count, 1);
        assert_eq!(result.length, size);
        assert_eq!(io::copy(&mut output, &mut io::sink()).unwrap(), size);
    }

    #[test]
    fn enforces_the_total_on_actual_bytes() {
        let file = json!({"name":"x","urls":["https://cdn.discordapp.com/file"]});
        let mut output = Cursor::new(Vec::new());
        let result = collect(&mut output, 42, &[file.clone(), file], 5, |_| Some(&b"123"[..]));
        assert!(result.is_err());
    }
}
