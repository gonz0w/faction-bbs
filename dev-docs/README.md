# Development documentation

[GitHub Issues](https://github.com/gonz0w/faction-bbs/issues) exclusively own work,
plans, dependencies, tests, progress and handoffs. Start with a finite ready issue,
then follow [the issue-only TDD workflow](workflow.md). No execution-plan directory,
roadmap, local TODO journal or agent status log replaces GitHub.

| Material | Purpose |
| --- | --- |
| [Engineering policy](../PROJECT.md) | Pinned method, selected profiles, lasting choices and stronger Faction contracts. |
| [Workflow](workflow.md) | Issue → acceptance tests → red/green/refactor → closing PR → verified issue closure. |
| [Architecture](architecture.md) | Current component and authority contracts, not work status. |
| [Member access](member-access.md) | What ordinary NNTP, IRC, XMPP and TTY clients can do and which paths need proof. |
| [Invited live chat](invited-live-chat.md) | Two-board consent, origin, isolation and failure rules in a test-only model. |
| [Invited IRC experiment](invited-irc.md) | Two linked IRC servers, private channel checks and the limits of nick-based identity. |
| [Verified IRC fixture](verified-irc.md) | Test-only separate board processes, verified service and authenticated board origins. |
| [Invited discussion rooms](invited-news.md) | Two-process NNTP reader experiment, publication consent and replica limits. |
| [Offline provider preparation](../docs/provider-preparation.md) | Member profile and card, and operator handoff. |
| [Durable provider policy](provider-policy.md) | Optional persistence, authority and failure semantics. |
| [Decisions](decisions/README.md) | Accepted/superseded technical decisions and their rationale. |
| [Research](research/README.md) | Dated investigations and experimental observations. |
| [Dependencies](dependencies/README.md) | Reviewed source/license/version graphs and checks. |
| [Delegation wire codecs](delegation-codecs.md) | Unverified wire profile, boundaries and source qualification. |
| [Extension contracts](extension-contracts.md) | Current file/identity/mail/door boundaries. |
| [Validation](validation/README.md) | Named software product observations. |
| [Executed evidence](evidence/README.md) | Immutable measured bytes/results and their verification. |
| [Alpha source package](alpha-source-package.md) | Rehearse a clean source export and verify its checksum before release review. |
| [Alpha source build](evidence/alpha-source-build.md) | Clean export, package inventory and locked host build. |
| [Alpha.2 source build](evidence/alpha2-source-build.md) | Development archive, dependency review and local console and chat checks with networking denied. |
| [Alpha.2 NetBSD rehearsal](evidence/alpha2-netbsd-rehearsal.md) | Native build, layout inspection, stopped replacement and recovery from alpha.1. |
| [Alpha NetBSD install](evidence/alpha-netbsd-install.md) | First install, approval, ANSI and plain SSH visits, room posts, chat and teardown. |
| [Alpha NetBSD recovery](evidence/alpha-netbsd-recovery.md) | Stopped backup, fresh restore, approval and overwrite refusal. |
| [Migration](migration.md) | Why local task tracking was retired. |
| [Historical archive](archive/README.md) | Non-authoritative provenance, never agent work instructions. |

Member/sysop/product docs live in [docs](../docs/README.md). The current runnable
software and support limits are in [README](../README.md), the
[NetBSD quickstart](../docs/quickstart-netbsd.md) and feature docs. Root
[AGENTS.md](../AGENTS.md) contains concise durable instructions, not a backlog.

[Native home-mail contract](native-home-mail.md) describes the optional direct-TLS transport, verified device codec and checkpoint boundary.

- [Native archive cursor and migration contract](native-mail-archive.md)

- [Bounded local mail inbox](local-mail-inbox.md): index-only navigation and selected-record acknowledgement.
