#![cfg(windows)]

#[path = "support/webview2.rs"]
mod support;

use support::*;
use windows::{
    core::BOOL,
    Win32::UI::WindowsAndMessaging::{
        IsIconic, IsWindowVisible, SW_HIDE, SW_SHOWMINNOACTIVE, SW_SHOWNOACTIVATE,
    },
};
use wry::{WebContext, WebView, WebViewBuilder, WebViewExtWindows};

fn builder(context: &mut WebContext) -> WebViewBuilder<'_> {
    WebViewBuilder::new_with_web_context(context)
        .with_html("<!doctype html><title>Visibility fixture</title>")
        .with_focused(false)
}

#[test]
fn controllers_follow_their_host_and_restore_each_views_visibility_intent() {
    let storage = tempfile::tempdir().expect("isolated WebView2 data folder");
    let mut context = WebContext::new(Some(storage.path().to_owned()));
    let host = TestWindow::new();
    let shell = builder(&mut context).build(&host).expect("shell");
    let service = builder(&mut context)
        .build_as_child(&host)
        .expect("service");
    let panel = builder(&mut context)
        .with_visible(false)
        .build_as_child(&host)
        .expect("hidden panel");

    assert_visibility(&shell, false, "hidden startup shell");
    assert_visibility(&service, false, "hidden startup service");
    host.show(SW_SHOWNOACTIVATE);
    assert!(unsafe { IsWindowVisible(host.0) }.as_bool());
    assert_visibility(&shell, true, "startup reveal");
    assert_visibility(&service, true, "visible service");
    assert_visibility(&panel, false, "explicitly hidden panel");

    host.show(SW_SHOWMINNOACTIVE);
    assert!(unsafe { IsIconic(host.0) }.as_bool());
    assert_visibility(&shell, false, "taskbar minimize");
    assert_visibility(&service, false, "service minimized with host");
    let late = builder(&mut context)
        .build_as_child(&host)
        .expect("late preload");
    assert_visibility(&late, false, "child created while minimized");
    panel.set_visible(true).expect("queue a show");
    service.set_visible(false).expect("queue a hide");
    assert_visibility(&panel, false, "show during minimize");
    host.show(SW_SHOWNOACTIVATE);
    assert!(!unsafe { IsIconic(host.0) }.as_bool());
    assert_visibility(&shell, true, "taskbar restore");
    assert_visibility(&late, true, "late child restored");
    assert_visibility(&panel, true, "queued show restored");
    assert_visibility(&service, false, "queued hide preserved");

    host.show(SW_HIDE);
    assert!(!unsafe { IsWindowVisible(host.0) }.as_bool());
    assert_visibility(&shell, false, "tray hide");
    assert_visibility(&panel, false, "panel hidden with host");
    drop(late);
    let other_host = TestWindow::new();
    panel
        .reparent(other_host.0 .0 as isize)
        .expect("move child to another host");
    host.show(SW_SHOWNOACTIVATE);
    assert_visibility(&shell, true, "tray restore");
    assert_visibility(&service, false, "explicit hide persists");
    assert_visibility(&panel, false, "original host cannot reveal a moved child");
    other_host.show(SW_SHOWNOACTIVATE);
    assert_visibility(&panel, true, "moved child follows its new host");
    drop(panel);
}

fn is_suspended(webview: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_3) -> bool {
    let mut suspended = BOOL::default();
    unsafe { webview.IsSuspended(&mut suspended) }.expect("read actual WebView2 suspension state");
    suspended.as_bool()
}

fn suspend(webview: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_3) {
    let (send, receive) = std::sync::mpsc::channel();
    let completion =
        webview2_com::TrySuspendCompletedHandler::create(Box::new(move |error, success| {
            let _ = send.send(error.map(|_| success));
            Ok(())
        }));
    unsafe { webview.TrySuspend(&completion) }.expect("submit suspension request");
    assert!(await_native(receive).expect("complete suspension"));
    assert!(is_suspended(webview));
}

#[test]
fn suspension_keeps_in_memory_state_and_restore_resumes_execution() {
    use std::time::Duration;
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_3;
    use windows::core::Interface;

    let storage = tempfile::tempdir().expect("isolated WebView2 data folder");
    let mut context = WebContext::new(Some(storage.path().to_owned()));
    let host = TestWindow::new();
    host.show(SW_SHOWNOACTIVATE);
    let view = builder(&mut context).build(&host).expect("fixture view");
    pump_for(Duration::from_millis(450));
    let core = unsafe { view.controller().CoreWebView2() }.expect("WebView2 core");
    let api: ICoreWebView2_3 = core.cast().expect("native suspension APIs");
    assert!(evaluate(
        &view,
        "Boolean(window.fixtureState = { count: 5, token: 1234 })"
    )
    .as_bool()
    .unwrap_or(false));
    evaluate(
        &view,
        "(setInterval(() => window.fixtureState.count++, 100), true)",
    );

    host.show(SW_SHOWMINNOACTIVE);
    assert_visibility(&view, false, "minimized before suspension");
    suspend(&api);
    pump_for(Duration::from_millis(900));
    assert!(is_suspended(&api));
    unsafe { api.Resume() }.expect("resume before showing");
    assert!(!is_suspended(&api));
    host.show(SW_SHOWNOACTIVATE);
    assert_eq!(evaluate(&view, "window.fixtureState.token"), 1234);
    let old = evaluate(&view, "window.fixtureState.count")
        .as_u64()
        .unwrap();
    pump_for(Duration::from_millis(450));
    assert!(
        evaluate(&view, "window.fixtureState.count")
            .as_u64()
            .unwrap()
            > old
    );

    host.show(SW_HIDE);
    suspend(&api);
    host.show(SW_SHOWNOACTIVATE);
    pump_for(Duration::from_millis(80));
    assert!(
        !is_suspended(&api),
        "native show also resumes a suspended controller"
    );
    assert_eq!(evaluate(&view, "window.fixtureState.token"), 1234);
}

#[derive(Default, Debug)]
struct Sample {
    cpu_ticks: u64,
    working_set: usize,
    private_bytes: usize,
}

fn process_ids(view: &WebView) -> Vec<u32> {
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Environment8;
    use windows::core::Interface;

    let environment: ICoreWebView2Environment8 = view.environment().cast().expect("process list");
    unsafe {
        let processes = environment
            .GetProcessInfos()
            .expect("WebView2 process group");
        let mut count = 0;
        processes.Count(&mut count).expect("process count");
        (0..count)
            .map(|index| {
                let mut pid = 0;
                processes
                    .GetValueAtIndex(index)
                    .unwrap()
                    .ProcessId(&mut pid)
                    .unwrap();
                u32::try_from(pid).expect("native PID")
            })
            .collect()
    }
}

fn process_sample(pid: u32) -> Option<Sample> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, FILETIME},
        System::{
            ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
            Threading::{
                GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
            },
        },
    };
    let handle =
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
    let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
    memory.cb = std::mem::size_of_val(&memory) as u32;
    let result = unsafe {
        let times = GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) != 0;
        let memory_ok = K32GetProcessMemoryInfo(
            handle,
            (&mut memory as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
            memory.cb,
        ) != 0;
        CloseHandle(handle);
        times && memory_ok
    };
    let ticks =
        |time: FILETIME| (u64::from(time.dwHighDateTime) << 32) + u64::from(time.dwLowDateTime);
    result.then_some(Sample {
        cpu_ticks: ticks(kernel) + ticks(user),
        working_set: memory.WorkingSetSize,
        private_bytes: memory.PrivateUsage,
    })
}

fn gpu_ticks(ids: &[u32]) -> Option<u64> {
    use std::{os::windows::process::CommandExt, process::Command};

    let ids = ids.iter().map(u32::to_string).collect::<Vec<_>>().join("|");
    let script = format!(
        r#"$ErrorActionPreference='Stop'; $s=(Get-Counter '\GPU Engine(*)\Running Time').CounterSamples;
        $sum=($s | Where-Object {{ $_.InstanceName -match '^pid_({ids})_' }} | Measure-Object RawValue -Sum).Sum;
        [uint64]$sum"#
    );
    let output = Command::new("powershell.exe")
        .creation_flags(0x0800_0000)
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            &script,
        ])
        .output()
        .ok()?;
    output.status.success().then_some(())?;
    std::str::from_utf8(&output.stdout)
        .ok()?
        .trim()
        .parse()
        .ok()
}

#[test]
#[ignore = "controlled Windows WebView2 CPU, GPU and memory experiment"]
fn compare_hidden_running_suspended_and_memory_low() {
    use serde_json::json;
    use std::{
        collections::HashMap,
        time::{Duration, Instant},
    };
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_19, ICoreWebView2_3, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
    };
    use windows::core::Interface;

    for mode in [
        "running",
        "suspended",
        "memory-low",
        "memory-low",
        "suspended",
        "running",
    ] {
        let storage = tempfile::tempdir().expect("isolated benchmark WebView2 profile");
        let mut context = WebContext::new(Some(storage.path().to_owned()));
        let host = TestWindow::new();
        host.show(SW_SHOWNOACTIVATE);
        let view = builder(&mut context).build(&host).unwrap();
        pump_for(Duration::from_millis(450));
        let core = unsafe { view.controller().CoreWebView2() }.unwrap();
        let suspension = core.cast::<ICoreWebView2_3>().unwrap();
        let memory = core.cast::<ICoreWebView2_19>().unwrap();
        let graphics = evaluate(
            &view,
            r#"
            (() => {
                const heap = new Uint8Array(64 * 1024 * 1024).fill(39);
                const canvas = document.createElement('canvas');
                canvas.width = canvas.height = 512;
                const gl = canvas.getContext('webgl');
                window.fixture = { heap, ticks: 0, marker: 42 };
                setInterval(() => {
                    const until = performance.now() + 18;
                    while (performance.now() < until) {
                        const i = (window.fixture.ticks * 4096) % heap.length;
                        heap[i] ^= 4;
                    }
                    if (gl) {
                        gl.clearColor((window.fixture.ticks % 2) * 0.5, 0, 0, 1);
                        gl.clear(gl.COLOR_BUFFER_BIT);
                        gl.finish();
                    }
                    window.fixture.ticks++;
                }, 100);
                return Boolean(gl);
            })()
        "#,
        );

        host.show(SW_SHOWMINNOACTIVE);
        assert_visibility(&view, false, "benchmark is invisible");
        pump_for(Duration::from_secs(2));
        let before_ticks = evaluate(&view, "window.fixture.ticks").as_u64().unwrap();
        match mode {
            "suspended" => suspend(&suspension),
            "memory-low" => unsafe {
                memory.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW)
            }
            .unwrap(),
            _ => {}
        }
        pump_for(Duration::from_millis(750));
        let ids = process_ids(&view);
        let before_gpu = gpu_ticks(&ids);
        let before: HashMap<_, _> = ids
            .iter()
            .filter_map(|&pid| Some((pid, process_sample(pid)?)))
            .collect();
        assert!(!before.is_empty());
        let started = Instant::now();
        pump_for(Duration::from_secs(8));
        let elapsed = started.elapsed();
        let after_gpu = gpu_ticks(&ids);
        let after: HashMap<_, _> = ids
            .iter()
            .filter_map(|&pid| Some((pid, process_sample(pid)?)))
            .collect();
        let cpu_ms = after
            .iter()
            .filter_map(|(pid, sample)| {
                Some(sample.cpu_ticks.saturating_sub(before.get(pid)?.cpu_ticks))
            })
            .sum::<u64>() as f64
            / 10_000.0;
        let working_set: usize = after.values().map(|sample| sample.working_set).sum();
        let private_bytes: usize = after.values().map(|sample| sample.private_bytes).sum();
        assert_eq!(is_suspended(&suspension), mode == "suspended");
        let resume_started = Instant::now();
        match mode {
            "suspended" => unsafe { suspension.Resume() }.unwrap(),
            "memory-low" => unsafe {
                memory.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL)
            }
            .unwrap(),
            _ => {}
        }
        let counts = evaluate(
            &view,
            "[window.fixture.marker, window.fixture.ticks, window.fixture.heap.length]",
        );
        assert_eq!(counts[0], 42);
        assert_eq!(counts[2], 64 * 1024 * 1024);
        let reads = counts[1].as_u64().unwrap() - before_ticks;
        if mode != "suspended" {
            assert!(reads > 0, "running mode continues page work");
        }
        println!(
            "{}",
            json!({
                "mode": mode, "intervalMs": elapsed.as_millis(), "cpuMs": cpu_ms,
                "gpuMs": before_gpu.zip(after_gpu).map(|(start, end)| (end.saturating_sub(start) as f64) / 10_000.0),
                "privateMiB": private_bytes as f64 / (1024.0 * 1024.0),
                "workingSetMiB": working_set as f64 / (1024.0 * 1024.0),
                "ticks": reads, "roundTripAfterResumeMs": resume_started.elapsed().as_millis(),
                "processCount": after.len(), "webgl": graphics,
            })
        );
        host.show(SW_SHOWNOACTIVATE);
        assert_eq!(evaluate(&view, "window.fixture.marker"), 42);
    }
}

#[test]
#[ignore = "controlled Windows WebView2 mixed-service resource experiment"]
fn compare_adaptive_service_mix() {
    use serde_json::json;
    use std::{
        collections::HashMap,
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        time::{Duration, Instant},
    };
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_3;
    use windows::core::Interface;

    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/reference", server.local_addr().unwrap());
    // Each run visits this page once and adaptive runs restore it once.
    let server = std::thread::spawn(move || {
        let mut responses = 0;
        for stream in server.incoming() {
            let mut stream = stream.unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut reader = BufReader::new(&stream);
            let mut first = String::new();
            if reader.read_line(&mut first).unwrap_or_default() == 0 {
                continue;
            }
            if !first.starts_with("GET /reference ") {
                let _ = write!(
                    stream,
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                continue;
            }
            let mut has_session = false;
            for line in reader.lines().map_while(Result::ok).take(100) {
                if line.is_empty() {
                    break;
                }
                if let Some((name, value)) = line.split_once(':') {
                    has_session |=
                        name.eq_ignore_ascii_case("cookie") && value.contains("fixture=active");
                }
            }
            let body = format!(
                "<!doctype html><main id='reference'>{}</main>",
                if has_session {
                    "persisted session"
                } else {
                    "new session"
                }
            );
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\nSet-Cookie: fixture=active; HttpOnly; Max-Age=86400; Path=/\r\nContent-Security-Policy: script-src 'none'; object-src 'none'\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
            responses += 1;
            if responses == 6 {
                return;
            }
        }
    });

    fn await_reference(view: &WebView) -> serde_json::Value {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            pump_for(Duration::from_millis(50));
            let marker = evaluate(
                view,
                "document.getElementById('reference')?.textContent ?? null",
            );
            if !marker.is_null() {
                return marker;
            }
            assert!(Instant::now() < deadline, "reference fixture did not load");
        }
    }

    for adaptive in [false, true, true, false] {
        let host = TestWindow::new();
        host.show(SW_SHOWNOACTIVATE);
        let temp = tempfile::tempdir().unwrap();
        let mut active_context = WebContext::new(Some(temp.path().join("continuous")));
        let mut quiet_context = WebContext::new(Some(temp.path().join("quiet")));
        let mut static_context = WebContext::new(Some(temp.path().join("reference")));
        let continuous = builder(&mut active_context).build_as_child(&host).unwrap();
        let quiet = builder(&mut quiet_context).build_as_child(&host).unwrap();
        let reference = |context: &mut WebContext| {
            WebViewBuilder::new_with_web_context(context)
                .with_url(&url)
                .with_focused(false)
                .build_as_child(&host)
                .unwrap()
        };
        let mut loaded_reference = Some(reference(&mut static_context));
        assert_eq!(
            await_reference(loaded_reference.as_ref().unwrap()),
            "new session"
        );
        evaluate(
            &continuous,
            r#"
          (() => {
            const canvas = document.body.appendChild(document.createElement('canvas'));
            const gl = canvas.getContext('webgl');
            window.updates = 0;
            window.maxUpdateGap = 0;
            window.lastNotification = Date.now();
            setInterval(() => {
              window.updates++;
              const now = Date.now();
              window.maxUpdateGap = Math.max(window.maxUpdateGap, now - window.lastNotification);
              window.lastNotification = now;
              if (gl) {
                gl.clearColor((window.updates % 7) / 7, 0, 0, 1);
                gl.clear(gl.COLOR_BUFFER_BIT);
              }
            }, 250);
            return true;
          })()
        "#,
        );
        evaluate(
            &quiet,
            r#"
          (() => {
            window.record = { marker: 42, ticks: 0, payload: new Uint8Array(32*1024*1024).fill(17) };
            setInterval(() => {
              const end = performance.now() + 10;
              while(performance.now() < end) window.record.payload[window.record.ticks % 128]++;
              window.record.ticks++;
            }, 100);
            return true;
          })()
        "#,
        );
        host.show(SW_HIDE);
        assert_visibility(&quiet, false, "mixed fixture background");
        pump_for(Duration::from_millis(400));
        let before_ticks = evaluate(&quiet, "window.record.ticks").as_u64().unwrap();
        let before_updates = evaluate(&continuous, "window.updates").as_u64().unwrap();
        let api: ICoreWebView2_3 = unsafe { quiet.controller().CoreWebView2() }
            .unwrap()
            .cast()
            .unwrap();
        let reference_ids = process_ids(loaded_reference.as_ref().unwrap());
        if adaptive {
            suspend(&api);
            drop(loaded_reference.take());
        }
        // Give the isolated browser process time to finish a real teardown.
        pump_for(Duration::from_secs(2));

        let mut ids = process_ids(&quiet);
        ids.extend(process_ids(&continuous));
        ids.extend(reference_ids.iter().copied());
        ids.sort_unstable();
        ids.dedup();
        let gpu_before = gpu_ticks(&ids);
        let before: HashMap<_, _> = ids
            .iter()
            .filter_map(|&id| Some((id, process_sample(id)?)))
            .collect();
        let measure = Instant::now();
        pump_for(Duration::from_secs(10));
        let elapsed_ms = measure.elapsed().as_millis();
        let after: HashMap<_, _> = ids
            .iter()
            .filter_map(|&id| Some((id, process_sample(id)?)))
            .collect();
        let gpu_after = gpu_ticks(&ids);
        let cpu_ticks: u64 = after
            .iter()
            .filter_map(|(id, sample)| {
                Some(sample.cpu_ticks.saturating_sub(before.get(id)?.cpu_ticks))
            })
            .sum();
        let working_set: usize = after.values().map(|sample| sample.working_set).sum();
        let private: usize = after.values().map(|sample| sample.private_bytes).sum();
        assert_eq!(is_suspended(&api), adaptive);
        let resume = Instant::now();
        if adaptive {
            unsafe { api.Resume() }.unwrap();
        }
        let retained = evaluate(
            &quiet,
            "[window.record.ticks, window.record.marker, window.record.payload.length]",
        );
        let resume_ms = resume.elapsed().as_millis();
        assert_eq!(retained[1], 42);
        assert_eq!(retained[2], 32 * 1024 * 1024);
        let remaining_updates =
            evaluate(&continuous, "window.updates").as_u64().unwrap() - before_updates;
        assert!(remaining_updates > 0, "protected service remains live");
        let restart_ms = if adaptive {
            let restart = Instant::now();
            let reopened = reference(&mut static_context);
            assert_eq!(await_reference(&reopened), "persisted session");
            Some(restart.elapsed().as_millis())
        } else {
            None
        };
        println!(
            "mix {}",
            json!({
                "adaptive": adaptive, "elapsedMs": elapsed_ms, "cpuMs": cpu_ticks as f64 / 10_000.0,
                "gpuRunningTimeTicks": gpu_before.zip(gpu_after).map(|(a,b)| b.saturating_sub(a)),
                "workingSetBytes": working_set, "privateBytes": private, "measuredProcesses": after.len(),
                "timerCallbacks": retained[0].as_u64().unwrap() - before_ticks,
                "continuousCallbacks": remaining_updates,
                "continuousMaxGapMs": evaluate(&continuous, "window.maxUpdateGap"),
                "referenceProcessesRemaining": reference_ids.iter().filter(|id| after.contains_key(id)).count(),
                "resumeMs": resume_ms, "reopenMs": restart_ms
            })
        );
    }
    server.join().unwrap();
}
