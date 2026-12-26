use super::events::{EventType, ExtendedLogEntry, ExtendedLogger, TestPhase};
use super::logging::LogLevel;

#[test]
fn test_event_type_display() -> Result<(), serde_json::Error> {
    for (event_type, expected) in [
        (EventType::TestStart, "test_start"),
        (EventType::Step, "step"),
        (EventType::Assertion, "assertion"),
    ] {
        let entry = ExtendedLogEntry {
            step_id: 1,
            ts_ms: 1,
            elapsed_ms: 0,
            test_name: "event_type_check".to_string(),
            event_type,
            level: LogLevel::Info,
            phase: TestPhase::Setup,
            sequence_num: 1,
            message: "msg".to_string(),
            context: None,
        };
        let json = serde_json::to_string(&entry)?;
        assert_eq!(event_type.to_string(), expected);
        assert!(json.contains(&format!("\"event_type\":\"{expected}\"")));
    }
    Ok(())
}

#[test]
fn test_test_phase_display() -> Result<(), serde_json::Error> {
    let mut logger = ExtendedLogger::disabled();
    for (phase, expected) in [
        (TestPhase::Setup, "setup"),
        (TestPhase::Execute, "execute"),
        (TestPhase::Verify, "verify"),
        (TestPhase::Teardown, "teardown"),
    ] {
        logger.set_phase(phase);
        assert_eq!(logger.current_phase, phase);
        assert_eq!(phase.to_string(), expected);
        let json = serde_json::to_string(&phase)?;
        assert_eq!(json, format!("\"{expected}\""));
    }
    Ok(())
}

#[test]
fn test_extended_logger_phases() {
    let mut logger = ExtendedLogger::disabled();
    assert_eq!(logger.current_phase, TestPhase::Setup);

    logger.set_phase(TestPhase::Execute);
    assert_eq!(logger.current_phase, TestPhase::Execute);

    logger.set_phase(TestPhase::Verify);
    assert_eq!(logger.current_phase, TestPhase::Verify);
}

#[test]
fn test_extended_logger_assertions() {
    let mut logger = ExtendedLogger::disabled();

    logger.assertion(true, "expected", "actual", "Test assertion");
    assert_eq!(logger.assertion_count, 1);
    assert_eq!(logger.assertion_passed, 1);

    logger.assertion(false, "expected", "different", "Failed assertion");
    assert_eq!(logger.assertion_count, 2);
    assert_eq!(logger.assertion_passed, 1);
}

#[test]
fn test_log_level_ordering() {
    assert!(LogLevel::Error.should_log(LogLevel::Debug));
    assert!(LogLevel::Warn.should_log(LogLevel::Debug));
    assert!(!LogLevel::Debug.should_log(LogLevel::Warn));
}

#[test]
fn test_extended_log_entry_serialization() -> Result<(), serde_json::Error> {
    let entry = ExtendedLogEntry {
        step_id: 1,
        ts_ms: 1_234_567_890,
        elapsed_ms: 100,
        test_name: "test_example".to_string(),
        event_type: EventType::Step,
        level: LogLevel::Info,
        phase: TestPhase::Execute,
        sequence_num: 1,
        message: "Test message".to_string(),
        context: None,
    };

    let json = serde_json::to_string(&entry)?;
    assert!(json.contains("\"event_type\":\"step\""));
    assert!(json.contains("\"phase\":\"execute\""));
    assert!(json.contains("\"level\":\"info\""));
    assert!(!json.contains("\"context\""));

    let decoded: ExtendedLogEntry = serde_json::from_str(&json)?;
    assert_eq!(decoded.step_id, 1);
    assert_eq!(decoded.ts_ms, 1_234_567_890);
    assert_eq!(decoded.elapsed_ms, 100);
    assert_eq!(decoded.test_name, "test_example");
    assert_eq!(decoded.event_type, EventType::Step);
    assert_eq!(decoded.level, LogLevel::Info);
    assert_eq!(decoded.phase, TestPhase::Execute);
    assert_eq!(decoded.sequence_num, 1);
    assert_eq!(decoded.message, "Test message");
    assert_eq!(decoded.context, None);
    Ok(())
}
