# Security Policy

## Supported Versions

| Version | Supported |
| --- | --- |
| `0.39.x` | Active |
| `< 0.39` | Superseded |

## Reporting a Vulnerability

Please report security vulnerabilities privately using GitHub Private Vulnerability Reporting on `https://github.com/tempextAI/cellblit`, or email `no-reply@tempext.com`. Do not open a public issue for an undisclosed vulnerability.

## Security Hardening

- OSC 8 URL scheme allowlists and control-byte rejection (`LinkPolicy`)
- Sanitize-before-fit untrusted terminal text helpers (`fit_sanitized_text_to_width`)
- Bracketed paste size bounds and recovery
- Window title and status escape filtering
- Bounded clip/opacity stacks (`256`) and refcounted `GraphemePool` compaction
- `unsafe_code = "deny"` confined strictly to OS terminal FFI boundaries
