use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use super::{
    AudioEngine, AudioError, AudioHost, CaptureBuffer, DeviceOpenOptions, Direction, choose_config,
    default_device, find_device, host_devices, list_capture_devices, list_devices,
    list_playback_devices, open_capture, spawn_capture, start_capture, start_capture_with,
    start_playback, start_playback_with,
};

#[derive(Clone, Copy)]
enum Failure {
    InputDevices,
    OutputDevices,
    DefaultInput,
    DefaultOutput,
}

struct FailingHost(Failure);

impl AudioHost for FailingHost {
    fn input_devices(&self) -> Result<Vec<cpal::Device>, AudioError> {
        Err(AudioError::Backend("input devices failed".to_string()))
    }

    fn output_devices(&self) -> Result<Vec<cpal::Device>, AudioError> {
        Err(AudioError::Backend("output devices failed".to_string()))
    }

    fn default_input_device(&self) -> Result<Option<cpal::Device>, AudioError> {
        match self.0 {
            Failure::DefaultInput => Err(AudioError::Backend("default input failed".to_string())),
            _ => Err(AudioError::Backend("input devices failed".to_string())),
        }
    }

    fn default_output_device(&self) -> Result<Option<cpal::Device>, AudioError> {
        match self.0 {
            Failure::DefaultOutput => Err(AudioError::Backend("default output failed".to_string())),
            _ => Err(AudioError::Backend("output devices failed".to_string())),
        }
    }
}

fn assert_backend<T>(result: Result<T, AudioError>, expected: &str) {
    assert!(
        matches!(result, Err(AudioError::Backend(ref message)) if message == expected),
        "the fake host must return Backend({expected:?})"
    );
}

#[test]
fn host_failures_are_returned_without_default_host() {
    assert_backend(
        list_playback_devices(&FailingHost(Failure::OutputDevices)),
        "output devices failed",
    );
    assert_backend(
        list_capture_devices(&FailingHost(Failure::InputDevices)),
        "input devices failed",
    );

    assert_backend(
        host_devices(&FailingHost(Failure::OutputDevices), Direction::Output),
        "output devices failed",
    );
    assert_backend(
        default_device(&FailingHost(Failure::DefaultOutput), Direction::Output),
        "default output failed",
    );
    assert_backend(
        list_devices(&FailingHost(Failure::InputDevices), Direction::Input),
        "input devices failed",
    );
    assert_backend(
        find_device(
            &FailingHost(Failure::DefaultOutput),
            Direction::Output,
            None,
        ),
        "default output failed",
    );
    assert_backend(
        choose_config(
            &FailingHost(Failure::DefaultInput),
            None,
            Direction::Input,
            &DeviceOpenOptions::new(),
        ),
        "default input failed",
    );

    let engine = Arc::new(Mutex::new(AudioEngine::new(48_000)));
    assert_backend(
        start_playback(&FailingHost(Failure::DefaultOutput), Arc::clone(&engine)),
        "default output failed",
    );
    assert_backend(
        start_playback_with(
            &FailingHost(Failure::DefaultOutput),
            engine,
            &DeviceOpenOptions::new(),
        ),
        "default output failed",
    );

    let buffer = Arc::new(Mutex::new(CaptureBuffer::new(
        super::super::capture::CaptureConfig::default(),
    )));
    assert_backend(
        start_capture(&FailingHost(Failure::DefaultInput), Arc::clone(&buffer)),
        "default input failed",
    );
    assert_backend(
        start_capture_with(
            &FailingHost(Failure::DefaultInput),
            Arc::clone(&buffer),
            &DeviceOpenOptions::new(),
        ),
        "default input failed",
    );
    assert_backend(
        open_capture(
            &FailingHost(Failure::DefaultInput),
            Arc::clone(&buffer),
            &DeviceOpenOptions::new(),
            Arc::new(AtomicBool::new(false)),
        ),
        "default input failed",
    );
    assert_backend(
        spawn_capture(
            FailingHost(Failure::DefaultInput),
            buffer,
            &DeviceOpenOptions::new(),
        ),
        "default input failed",
    );
}
