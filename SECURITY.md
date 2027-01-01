# Security Policy

## Reporting a Vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities.

Instead, report security issues privately using **GitHub Private Vulnerability Reporting** (Security tab → *Report a vulnerability* / Security Advisories) on this repository:

- https://github.com/markovarghese/badminton-openskill/security/advisories/new

Please include:
- A clear description of the issue and potential impact
- Steps to reproduce or a minimal proof of concept
- Any suggested remediation if known

## Scope Notes

- The production web server is read-only and serves traffic exclusively from an in-memory snapshot; it has no user authentication or write endpoints.
- The JSON API is rate limited per visitor (IPv4 address or IPv6 /64 block; see `docs/SPEC.md` section 6.1) and returns only derived age groups, never birth years or exact ages.
- Reports affecting dependency security, HTTP/CSP/header hardening, SQL/TDS client handling, or GitHub Actions workflow security are very welcome.
