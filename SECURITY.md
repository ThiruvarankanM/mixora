# Security policy

## Reporting a vulnerability

Do not open a public issue. Use GitHub's
[private vulnerability reporting](https://docs.github.com/code-security/security-advisories/guidance-on-reporting-and-writing-information-about-vulnerabilities/privately-reporting-a-security-vulnerability)
on this repository.

Include the affected version or commit, steps to reproduce and the impact.
We aim to acknowledge reports within 5 working days.

## Scope

The control API, remote guest links, plugin sandbox and show-file parsing are
security boundaries. Bugs that let a network client, guest, plugin or show file
execute code, read files or disrupt the program output are in scope.
