#!/usr/bin/env python3
"""Qualify explicit provider embedding sources against existing locked archives.

Inspect complete selected Linux/NetBSD/macOS source trees, licenses and features,
including upstream build/test/CI files. Never execute upstream CI. This source
qualification does not establish native TLS behavior or a security audit.
"""
import argparse
import fnmatch
import json
import re
import shlex
import subprocess
import tarfile
import tomllib
from pathlib import Path

from check_network_mail_dependencies import (REGISTRY, TARGETS, digest, require,
    scan_tree, scan_package, scan_local, selected_packages, verify_archive_source)
from check_provider_auth_dependencies import existing_checks
import check_delegation_codec_dependencies as delegation_codec

ROOT = Path(__file__).resolve().parents[1]
REL = 'crates/faction-provider'
MANIFEST = ROOT / REL / 'Cargo.toml'
INVENTORY = ROOT / 'dev-docs/dependencies/provider.json'


def validate_profile(manifest, workspace):
    expected = {'package': {'name': 'faction-provider', 'version': '0.1.0-alpha.1',
                'edition': '2024', 'rust-version': '1.96', 'license': 'BSD-3-Clause', 'publish': False},
                'workspace': {}, 'features': {'default': [], 'blob-iq': ['dep:faction-xmpp'],
                    'durable-policy': ['dep:rustix'], 'delegation-records': [], 'delegation-services': [], 'delegation-issuer': ['delegation-records', 'delegation-services'], 'delegation-wire': ['delegation-issuer', 'dep:faction-delegation-codec', 'dep:rustix'], 'delegation-verifier': ['delegation-wire'],
                    'preparation': ['dep:toml', 'toml/display'],
                    'operator': ['durable-policy', 'preparation', 'dep:faction-unix']},
                'dependencies': {'faction-delegation-codec': {'path': '../faction-delegation-codec', 'optional': True, 'default-features': False}, 'faction-files': {'path': '../faction-files'}, 'openssl': '=0.10.81',
                                 'faction-xmpp': {'path': '../faction-xmpp', 'optional': True},
                    'rustix': {'version': '=1.1.5', 'default-features': False,
                               'features': ['std', 'fs', 'process', 'net', 'event'], 'optional': True},
                    'toml': {'version': '=1.1.8', 'default-features': False,
                             'features': ['std', 'parse', 'serde'], 'optional': True},
                    'faction-unix': {'path': '../faction-unix', 'optional': True}},
                'bin': [{'name': 'faction-provider', 'path': 'src/main.rs', 'required-features': ['operator']}]}
    require(manifest == expected, 'provider profile changed; selected source review required')
    require(not any(fnmatch.fnmatchcase(REL, member.rstrip('/'))
                    for member in workspace['workspace'].get('members', [])),
            'provider must remain outside the ordinary product workspace')
    require(not any(key in workspace for key in ['patch', 'replace']), 'unreviewed dependency replacement')


def validate_product_edges(manifests):
    client = 'crates/faction-client/Cargo.toml'
    features = {'default': [],
                'native-mail': ['dep:faction-omemo', 'faction-omemo/native'],
                'network-mail': ['native-mail', 'dep:faction-xmpp', 'dep:tokio', 'dep:roxmltree'],
                'device-provider': ['network-mail', 'dep:faction-provider', 'faction-provider/preparation', 'tokio/sync'],
                'own-home-provider': ['device-provider', 'faction-provider/delegation-verifier']}
    edge = {'path': '../faction-provider', 'optional': True, 'default-features': False}
    for name, manifest in manifests.items():
        require(not any(key in manifest for key in ['patch', 'replace']), 'unreviewed dependency replacement')
        if name == client:
            require(manifest.get('features') == features, 'client provider feature profile changed')
            require(manifest.get('dependencies', {}).get('faction-provider') == edge,
                    'client provider must remain the exact default-off local dependency')
        for section in ['dependencies', 'build-dependencies', 'dev-dependencies']:
            tables = [(section, manifest.get(section, {}))]
            tables += [('target', target.get(section, {})) for target in manifest.get('target', {}).values()]
            tables += [('workspace', manifest.get('workspace', {}).get(section, {}))]
            for location, dependencies in tables:
                for alias, dependency in dependencies.items():
                    provider = alias == 'faction-provider' or (isinstance(dependency, dict) and
                        (dependency.get('package') == 'faction-provider'
                         or Path(dependency.get('path', '')).name == 'faction-provider'))
                    if provider:
                        require(name == client and location == 'dependencies'
                                and alias == 'faction-provider' and dependency == edge,
                                'provider cannot be an ordinary product dependency')


def validate_graph(metadata, enabled):
    own_home = enabled == 'own-home-provider'
    profile = 'own-home-provider' if own_home else ('device-provider' if enabled else 'ordinary-root')
    for package, features in selected_packages(metadata):
        validate_codec_composition(profile, package, features)
    selected = [(package, features) for package, features in selected_packages(metadata)
                if package['name'] == 'faction-provider']
    require(bool(selected) == bool(enabled), 'provider leaked into an ordinary graph or is absent from the selected graph')
    if enabled:
        expected = (['delegation-issuer', 'delegation-records', 'delegation-services',
                     'delegation-verifier', 'delegation-wire', 'preparation']
                    if own_home else ['preparation'])
        require(len(selected) == 1 and selected[0][1] == expected,
                'client provider must select its exact explicit profile; operator and durability stay separate')
    if own_home:
        delegation_codec.validate_own_home_graph(metadata)


# These exact selected identities were absent from all previously qualified root
# graphs. Lockfile resolution alone never admits them to an ordinary/core graph.
CODEC_ONLY = {('httparse','1.10.1'), ('form_urlencoded','1.2.2'), ('percent-encoding','2.3.2')}

def validate_codec_composition(profile, package, features):
    key=(package['name'],package.get('version'))
    if package['name'] in {name for name, _ in CODEC_ONLY}:
        require(profile in {'delegation-wire','delegation-wire,durable-policy','delegation-verifier','delegation-verifier,durable-policy','operator,delegation-verifier','own-home-provider'}, 'codec-only source leaked into ordinary/core graph')
        delegation_codec.validate_selected(package,features)
    if package['name']=='faction-delegation-codec':
        require(profile in {'delegation-wire','delegation-wire,durable-policy','delegation-verifier','delegation-verifier,durable-policy','operator,delegation-verifier','own-home-provider'} and features==[], 'codec local edge leaked into ordinary/core graph')



def provider_source_checks(root_lock, provider_lock):
    normal={'package':[p for p in provider_lock['package'] if p['name'] not in {name for name,_ in CODEC_ONLY}]}
    checks=existing_checks(root_lock,normal)
    for p in provider_lock['package']:
        if p['name'] not in {name for name,_ in CODEC_ONLY}: continue
        key=(p['name'],p['version']); approved=delegation_codec.APPROVED.get(key)
        full=(p['name'],p['version'],p.get('source'))
        require(approved is not None and key in CODEC_ONLY and full not in checks
                and p.get('source')==REGISTRY and p.get('checksum')==approved['checksum'], 'unreviewed optional codec locked source')
        checks[full]=p['checksum']
    return checks


def check_inventory(path, current):
    require(path.is_file() and path.read_text() == current,
            'provider inventory changed; preserve evidence and review source/license/features before --write')


def _job(text, name):
    jobs = re.findall(r'(?ms)^  ' + re.escape(name) + r':\n(.*?)(?=^  [A-Za-z_][A-Za-z_0-9]*:\n|\Z)', text)
    require(len(jobs) == 1, name + ' CI job missing or duplicated')
    return jobs[0]


def _step(job, name):
    steps = re.findall(r'(?ms)^      - name: ' + re.escape(name) + r'\n(.*?)(?=^      - |\Z)', job)
    require(len(steps) == 1, name + ' CI step missing or duplicated')
    require(not re.search(r'^        (?:if|continue-on-error|shell):', steps[0], re.M), 'conditional or overridden CI step refused')
    return steps[0]


def _lines(step, allowed):
    blocks = re.findall(r'(?m)^        run: \|\n((?:          [^\n]*\n|\n)*)', step)
    require(len(blocks) == 1, 'literal straight-line CI run block missing')
    lines = [line.strip() for line in blocks[0].splitlines() if line.strip() and not line.strip().startswith('#')]
    for line in lines:
        require('`' not in line and '$(' not in line and not line.endswith('\\'), 'indirect shell control refused')
        lexer = shlex.shlex(line, posix=True, punctuation_chars=';&|<>'); lexer.whitespace_split = True
        words = list(lexer)
        require(words and words[0] in allowed, 'non-straight-line provider CI command refused')
        require(not any(word in {';', '&', '&&', '|', '||', '<', '<<', '<<<'} for word in words), 'shell control or inert heredoc refused')
    return lines


TOOLCHAIN = 'rustup toolchain install 1.96.0 --profile minimal --component rustfmt --component clippy'


def root_warm_commands():
    return ['cargo metadata --locked --manifest-path Cargo.toml --format-version 1 --filter-platform ' + target
            + (' --features faction-client/' + feature if feature else '') + ' > /dev/null'
            for feature in ['', 'native-mail', 'network-mail', 'device-provider', 'own-home-provider'] for target in TARGETS]


def provider_warm_commands():
    return ['cargo metadata --locked --manifest-path ' + REL + '/Cargo.toml --format-version 1 --filter-platform ' + target
            + (' --features ' + feature if feature else '') + ' > /dev/null'
            for feature in ['', 'blob-iq', 'durable-policy', 'preparation', 'operator', 'delegation-records', 'delegation-records,durable-policy', 'delegation-services', 'delegation-services,durable-policy', 'delegation-services,delegation-records,durable-policy', 'delegation-issuer', 'delegation-issuer,durable-policy', 'delegation-wire', 'delegation-wire,durable-policy', 'delegation-verifier', 'delegation-verifier,durable-policy', 'operator,delegation-verifier'] for target in TARGETS]


def validate_warm_order(job):
    first = job.index('          python3 tools/check_provider_dependencies.py\n')
    prefix = job[:first]
    for command in root_warm_commands() + provider_warm_commands():
        require(prefix.splitlines().count('          ' + command) == 1,
                'every checked graph must warm online and locked before the first offline guard')
    require(not re.search(r'^          cargo (?:build|test|clippy) ', prefix, re.M),
            'source qualification must precede compilation')


def operator_commands():
    commands = [TOOLCHAIN] + root_warm_commands() + provider_warm_commands()
    commands += ['python3 tools/check_provider_dependencies.py',
                 'cargo fmt --manifest-path ' + REL + '/Cargo.toml -- --check']
    for feature in ['durable-policy', 'operator', 'delegation-services',
                    'delegation-services,durable-policy', 'delegation-services,delegation-records,durable-policy', 'delegation-issuer', 'delegation-issuer,durable-policy', 'delegation-wire', 'delegation-wire,durable-policy']:
        commands += ['cargo clippy --manifest-path ' + REL + '/Cargo.toml --all-targets --release --locked --features ' + feature + ' -- -D warnings',
                     'cargo test --manifest-path ' + REL + '/Cargo.toml --release --locked --features ' + feature + ' -- --test-threads=1']
    return commands


def durable_verifier_commands():
    return [
        'cargo clippy --manifest-path ' + REL + '/Cargo.toml --all-targets --release --locked --features delegation-verifier,durable-policy -- -D warnings',
        'cargo test --manifest-path ' + REL + '/Cargo.toml --release --locked --features delegation-verifier,durable-policy -- --test-threads=1',
    ]


def operator_proof_commands():
    return ['python3 tools/check_provider_dependencies.py',
            'cargo build --manifest-path ' + REL + '/Cargo.toml --bin faction-provider --features operator --release --locked',
            'cargo build -p faction-client --features device-provider --bin faction-client --example device_provider_console_fixture --release --locked',
            'umask 077', 'mkdir -m 700 "$RUNNER_TEMP/faction284-console-OWNED"',
            'printf \'%s\\n\' \'Owned maintained-provider operator proof\' > "$RUNNER_TEMP/faction284-console-OWNED/OWNED"',
            'python3 tools/probe_provider_operator.py --client "$CARGO_TARGET_DIR/release/faction-client" --fixture "$CARGO_TARGET_DIR/release/examples/device_provider_console_fixture" --operator "$CARGO_TARGET_DIR/release/faction-provider" --owned-root "$RUNNER_TEMP/faction284-console-OWNED" --openssl openssl --output "$RUNNER_TEMP/faction284-console-OWNED/result.json" --prepared']


def own_home_console_commands():
    return [
        'python3 tools/check_provider_dependencies.py',
        'cargo build --manifest-path crates/faction-provider/Cargo.toml --bin faction-provider --features operator,delegation-verifier --release --locked',
        'cargo build -p faction-client --features own-home-provider --bin faction-client --example device_provider_console_fixture --release --locked',
        'umask 077',
        'mkdir -m 700 "$RUNNER_TEMP/faction322-console-OWNED"',
        'printf \'%s\\n\' \'Owned authenticated-provider console proof\' > "$RUNNER_TEMP/faction322-console-OWNED/OWNED"',
        'python3 tools/probe_device_provider_console.py --client "$CARGO_TARGET_DIR/release/faction-client" --fixture "$CARGO_TARGET_DIR/release/examples/device_provider_console_fixture" --operator "$CARGO_TARGET_DIR/release/faction-provider" --route own-home --owned-root "$RUNNER_TEMP/faction322-console-OWNED" --openssl openssl --output "$RUNNER_TEMP/faction322-console-OWNED/result.json"',
    ]


# This separately pinned step uses octal0077 (=077). Historical counted
# steps stay byte-identical; this exact contract rejects relaxed0022 modes.
SMALL_GET_STEP_NAME = 'Characterize one ignored small own-home Get'
SMALL_GET_STEP = r"""      - name: Characterize one ignored small own-home Get
        env:
          CARGO_TARGET_DIR: ${{ runner.temp }}/faction-provider
          CARGO_BUILD_JOBS: 2
          RUSTUP_TOOLCHAIN: 1.96.0
          FACTION326_ROOT: ${{ runner.temp }}/faction326-small-get-OWNED
        run: |
          umask 0077
          mkdir -m 700 "$FACTION326_ROOT"
          printf '%s\n' 'Owned one-shot small Get characterization' > "$FACTION326_ROOT/OWNED"
          mkdir -m 700 "$FACTION326_ROOT/capture321" "$FACTION326_ROOT/capture318" "$FACTION326_ROOT/core" "$FACTION326_ROOT/tmp"
          FACTION326_STATUS=0
          timeout --signal=TERM --kill-after=5s 90s env FACTION321_CAPTURE_DIR="$FACTION326_ROOT/capture321" FACTION318_CAPTURE_DIR="$FACTION326_ROOT/capture318" FACTION322_CORE_FIXTURE_RETENTION="$FACTION326_ROOT/core" TMPDIR="$FACTION326_ROOT/tmp" cargo test --manifest-path crates/faction-provider/Cargo.toml --features operator,delegation-verifier --lib --release --locked --offline authority::services::publication::tests::composed_loop_tests::characterize_one_small_get_through_both_maintained_loops -- --exact --ignored --nocapture --test-threads=1 > "$FACTION326_ROOT/stdout.log" 2> "$FACTION326_ROOT/stderr.log" || FACTION326_STATUS=$?
          python3 tools/check_small_get_observation.py --status "$FACTION326_STATUS" --stdout "$FACTION326_ROOT/stdout.log" --stderr "$FACTION326_ROOT/stderr.log"
"""


def validate_ci(text):
    # Recognize this reviewed workflow's literal jobs/steps only. This does not
    # interpret general YAML/shell semantics or establish global workflow trust.
    provider = _job(text, 'provider')
    require(not re.search(r'^    (?:if|continue-on-error|shell|strategy):', provider, re.M), 'conditional provider CI job refused')
    for setting in ['runs-on: ubuntu-24.04', 'timeout-minutes: 15']:
        require(provider.splitlines().count('    ' + setting) == 1, 'provider CI platform or timeout changed')
    step = _step(provider, 'Validate the opt-in attachment provider')
    for setting in ['CARGO_BUILD_JOBS: 2', 'RUSTUP_TOOLCHAIN: 1.96.0', 'CARGO_TARGET_DIR: ${{ runner.temp }}/faction-provider']:
        require(step.splitlines().count('          ' + setting) == 1, 'provider CI resource/toolchain environment changed')
    lines = _lines(step, {'rustup', 'cargo', 'python3'})
    commands = ['rustup toolchain install 1.96.0 --profile minimal --component rustfmt --component clippy']
    commands += ['cargo metadata --locked --manifest-path ' + REL + '/Cargo.toml --format-version 1 --filter-platform ' + target + ' > /dev/null' for target in TARGETS]
    commands += ['cargo metadata --locked --manifest-path ' + REL + '/Cargo.toml --format-version 1 --filter-platform ' + target + ' --features blob-iq > /dev/null' for target in TARGETS]
    commands += ['cargo metadata --locked --manifest-path ' + REL + '/Cargo.toml --format-version 1 --filter-platform ' + target + ' --features ' + feature + ' > /dev/null' for feature in ['durable-policy', 'preparation', 'operator', 'delegation-records', 'delegation-records,durable-policy', 'delegation-services', 'delegation-services,durable-policy', 'delegation-services,delegation-records,durable-policy', 'delegation-issuer', 'delegation-issuer,durable-policy', 'delegation-wire', 'delegation-wire,durable-policy', 'delegation-verifier', 'delegation-verifier,durable-policy', 'operator,delegation-verifier'] for target in TARGETS]
    commands += ['python3 tools/check_provider_dependencies.py',
                 'cargo fmt --manifest-path ' + REL + '/Cargo.toml -- --check',
                 'cargo clippy --manifest-path ' + REL + '/Cargo.toml --all-targets --release --locked -- -D warnings',
                 'cargo test --manifest-path ' + REL + '/Cargo.toml --release --locked -- --test-threads=1',
                 'cargo clippy --manifest-path ' + REL + '/Cargo.toml --all-targets --release --locked --features blob-iq -- -D warnings',
                 'cargo test --manifest-path ' + REL + '/Cargo.toml --release --locked --features blob-iq -- --test-threads=1']
    commands += ['cargo clippy --manifest-path ' + REL + '/Cargo.toml --all-targets --release --locked --features preparation -- -D warnings',
                 'cargo test --manifest-path ' + REL + '/Cargo.toml --release --locked --features preparation -- --test-threads=1']
    for feature in ['delegation-records', 'delegation-records,durable-policy']:
        commands += ['cargo clippy --manifest-path ' + REL + '/Cargo.toml --all-targets --release --locked --features ' + feature + ' -- -D warnings',
                     'cargo test --manifest-path ' + REL + '/Cargo.toml --release --locked --features ' + feature + ' -- --test-threads=1']
    require(lines == commands, 'provider CI must qualify exact selected sources before locked validation')
    client = _job(text, 'provider_client')
    require(not re.search(r'^    (?:if|continue-on-error|shell|strategy|needs|permissions):', client, re.M),
            'conditional or overridden provider client CI job refused')
    for setting in ['runs-on: ubuntu-24.04', 'timeout-minutes: 15']:
        require(client.splitlines().count('    ' + setting) == 1, 'provider client CI platform or timeout changed')
    names = re.findall(r'^      - name: (.*)$', client, re.M)
    require(names == ['Fetch the public repository revision', 'Warm the selected provider client source graphs',
                      'Validate the native authenticated attachment client', 'Validate the prepared provider operator console'],
            'provider client CI must fetch, qualify and validate in its dedicated job')
    require(text.splitlines().count('      - name: Validate the native authenticated attachment client') == 1,
            'native client validation must run exactly once in its dedicated job')
    fetch = _step(client, 'Fetch the public repository revision')
    for setting in ['REPOSITORY_URL: ${{ github.server_url }}/${{ github.repository }}.git', 'CHECKOUT_SHA: ${{ github.sha }}']:
        require(fetch.splitlines().count('          ' + setting) == 1, 'provider client checkout identity changed')
    require(_lines(fetch, {'git'}) == ['git init .', 'git remote add origin "$REPOSITORY_URL"',
                                      'git fetch --no-tags --depth=1 origin "$CHECKOUT_SHA"',
                                      'git checkout --detach FETCH_HEAD'],
            'provider client CI must fetch the exact public repository revision')
    client_warm = _step(client, 'Warm the selected provider client source graphs')
    for setting in ['CARGO_BUILD_JOBS: 2', 'RUSTUP_TOOLCHAIN: 1.96.0', 'CARGO_TARGET_DIR: ${{ runner.temp }}/faction-provider']:
        require(client_warm.splitlines().count('          ' + setting) == 1, 'provider client warmup environment changed')
    require(_lines(client_warm, {'rustup', 'cargo'}) == [TOOLCHAIN] + root_warm_commands() + provider_warm_commands(),
            'provider client CI must warm every checked graph online and locked')
    validate_warm_order(client)
    native = _step(client, 'Validate the native authenticated attachment client')
    for setting in ['CARGO_BUILD_JOBS: 2', 'RUSTUP_TOOLCHAIN: 1.96.0', 'CARGO_TARGET_DIR: ${{ runner.temp }}/faction-provider']:
        require(native.splitlines().count('          ' + setting) == 1, 'native provider CI resource/toolchain environment changed')
    commands = ['cargo metadata --locked --format-version 1 --filter-platform ' + target
                + ' --features faction-client/device-provider > /dev/null' for target in TARGETS]
    commands += ['python3 tools/check_provider_dependencies.py',
                 'cargo clippy -p faction-client --features device-provider --all-targets --release --locked -- -D warnings']
    commands += [
        'cargo build -p faction-client --features device-provider --bin faction-client --example device_provider_console_fixture --release --locked',
        'umask 077',
        'mkdir -m 700 "$RUNNER_TEMP/faction286-setup-OWNED"',
        'cp "$CARGO_TARGET_DIR/release/faction-client" "$RUNNER_TEMP/faction286-setup-OWNED/faction-client"',
        'sha256sum "$RUNNER_TEMP/faction286-setup-OWNED/faction-client"',
        'mkdir -m 700 "$RUNNER_TEMP/faction286-setup-OWNED/captures"',
        'env FACTION_SETUP_CLIENT_EXE="$RUNNER_TEMP/faction286-setup-OWNED/faction-client" FACTION_SETUP_CAPTURE_DIR="$RUNNER_TEMP/faction286-setup-OWNED/captures" cargo test -p faction-client --features device-provider --all-targets --release --locked -- --test-threads=1',
        'mkdir -m 700 "$RUNNER_TEMP/faction280-console-OWNED"',
        "printf '%s\\n' 'Owned authenticated-provider console proof' > \"$RUNNER_TEMP/faction280-console-OWNED/OWNED\"",
        'python3 tools/probe_device_provider_console.py --client "$CARGO_TARGET_DIR/release/faction-client" --fixture "$CARGO_TARGET_DIR/release/examples/device_provider_console_fixture" --owned-root "$RUNNER_TEMP/faction280-console-OWNED" --openssl openssl --output "$RUNNER_TEMP/faction280-console-OWNED/result.json"',
    ]
    require(_lines(native, {'cargo', 'python3', 'umask', 'mkdir', 'printf', 'cp', 'sha256sum', 'env'}) == commands,
            'native provider CI must qualify selected sources before all-target locked validation')
    proof_name = 'Validate the prepared provider operator console'
    require(text.splitlines().count('      - name: ' + proof_name) == 1,
            'prepared operator console proof must run exactly once')
    proof = _step(client, proof_name)
    for setting in ['CARGO_BUILD_JOBS: 2', 'RUSTUP_TOOLCHAIN: 1.96.0', 'CARGO_TARGET_DIR: ${{ runner.temp }}/faction-provider']:
        require(proof.splitlines().count('          ' + setting) == 1, 'prepared operator proof environment changed')
    require(_lines(proof, {'python3', 'cargo', 'umask', 'mkdir', 'printf'}) == operator_proof_commands(),
            'prepared operator proof must follow client validation with fresh source qualification')
    for command in operator_proof_commands()[1:]:
        if command.startswith('cargo build ') or 'faction284-console-OWNED' in command:
            expected = 2 if command.startswith('cargo build -p faction-client ') else 1
            require(text.splitlines().count('          ' + command) == expected,
                    'prepared operator proof command duplicated or moved outside its guarded step')
    own_name = 'Validate the own-home encrypted attachment console'
    require(text.splitlines().count('      - name: ' + own_name) == 1,
            'own-home console proof must run exactly once')
    own_proof = _step(_job(text, 'own_home_client'), own_name)
    for setting in ['CARGO_BUILD_JOBS: 2', 'RUSTUP_TOOLCHAIN: 1.96.0', 'CARGO_TARGET_DIR: ${{ runner.temp }}/faction-provider']:
        require(own_proof.splitlines().count('          ' + setting) == 1,
                'own-home console proof environment changed')
    require(_lines(own_proof, {'python3', 'cargo', 'umask', 'mkdir', 'printf'}) == own_home_console_commands(),
            'own-home console proof must use the qualified real composed operator and explicit client')
    # Every fresh job must materialize every graph read by the offline guard.
    warm = _step(provider, 'Warm the selected native attachment source graphs')
    require(_lines(warm, {'rustup', 'cargo'}) == [TOOLCHAIN] + root_warm_commands(),
            'provider root warmup must cover every checked ordinary graph online and locked')
    validate_warm_order(provider)
    operator = _job(text, 'provider_operator')
    require(not re.search(r'^    (?:if|continue-on-error|shell|strategy):', operator, re.M), 'conditional operator CI job refused')
    for setting in ['runs-on: ubuntu-24.04', 'timeout-minutes: 15']:
        require(operator.splitlines().count('    ' + setting) == 1, 'operator CI platform or timeout changed')
    selected = _step(operator, 'Validate durable provider policy and operator')
    for setting in ['CARGO_BUILD_JOBS: 2', 'RUSTUP_TOOLCHAIN: 1.96.0', 'CARGO_TARGET_DIR: ${{ runner.temp }}/faction-provider-operator']:
        require(selected.splitlines().count('          ' + setting) == 1, 'operator CI resource/toolchain environment changed')
    require(_lines(selected, {'rustup', 'cargo', 'python3'}) == operator_commands(),
            'operator CI must qualify all selected sources before locked API and CLI validation')
    validate_warm_order(operator)
    durable = _job(text, 'provider_verifier_durable')
    require(durable.split('    steps:\n', 1)[0] ==
            '    name: Optional durable retrieval verifier\n    needs: [provider_operator]\n'
            '    runs-on: ubuntu-24.04\n    timeout-minutes: 15\n',
            'durable verifier must follow the operator with unchanged platform and limits')
    require(re.findall(r'^      - name: (.*)$', durable, re.M) ==
            ['Fetch the public repository revision', 'Validate durable retrieval verifier'],
            'durable verifier must fetch and independently qualify exactly its final pair')
    require(_step(durable, 'Fetch the public repository revision') == fetch,
            'durable verifier must freshly fetch the exact workflow revision')
    verification = _step(durable, 'Validate durable retrieval verifier')
    require(verification.split('        run: |\n', 1)[0] ==
            '        env:\n'
            '          CARGO_TARGET_DIR: ${{ runner.temp }}/faction-provider-verifier-durable\n'
            '          CARGO_BUILD_JOBS: 2\n'
            '          RUSTUP_TOOLCHAIN: 1.96.0\n',
            'durable verifier resource/toolchain environment changed')
    commands = ([TOOLCHAIN] + root_warm_commands() + provider_warm_commands() +
                ['python3 tools/check_provider_dependencies.py'] + durable_verifier_commands())
    require(_lines(verification, {'rustup', 'cargo', 'python3'}) == commands,
            'durable verifier must materialize all checked graphs before its unchanged pair')
    require(verification.split('        run: |\n', 1)[1] == ''.join('          ' + command + '\n' for command in commands),
            'durable verifier cannot hide trailing job overrides or extra step fields')
    require(durable == durable.split('    steps:\n', 1)[0] + '    steps:\n' +
            '      - name: Fetch the public repository revision\n' + fetch +
            '      - name: Validate durable retrieval verifier\n' + verification,
            'durable verifier must contain only its exact header, checkout and guarded validation')
    validate_warm_order(durable)
    # Each service validation belongs to its exact consumer, with no extra copy.
    for command in operator_commands() + durable_verifier_commands():
        if command.startswith(('cargo clippy ', 'cargo test ')) and any(' --features ' + f in command for f in ['delegation-services','delegation-issuer','delegation-wire','delegation-verifier']):
            require(sum(line.strip() == command for line in text.splitlines()) == 1,
                    'service CI validation must run exactly once in its required job')
    for operation in ['clippy','test']:
        command='cargo '+operation+' --manifest-path '+REL+'/Cargo.toml'+(' --all-targets' if operation=='clippy' else '')+' --release --locked --features delegation-verifier'+(' -- -D warnings' if operation=='clippy' else ' -- --test-threads=1')
        require(sum(line.strip()==command for line in text.splitlines())==1,'verifier CI validation must run exactly once')
    own_commands = ['python3 -m unittest discover -s tools -p test_own_home_dependencies.py',
                 'python3 tools/check_provider_dependencies.py',
                 'cargo clippy -p faction-client --features own-home-provider --all-targets --release --locked -- -D warnings',
                 'cargo build -p faction-client --features own-home-provider --bin faction-client --release --locked',
                 'umask 077',
                 'mkdir -m 700 "$RUNNER_TEMP/faction322-setup-OWNED"',
                 'printf \'%s\\n\' \'Owned own-home attachment client setup tests\' > "$RUNNER_TEMP/faction322-setup-OWNED/OWNED"',
                 'cp "$CARGO_TARGET_DIR/release/faction-client" "$RUNNER_TEMP/faction322-setup-OWNED/faction-client"',
                 'sha256sum "$RUNNER_TEMP/faction322-setup-OWNED/faction-client"',
                 'mkdir -m 700 "$RUNNER_TEMP/faction322-setup-OWNED/captures"',
                 'env FACTION_SETUP_CLIENT_EXE="$RUNNER_TEMP/faction322-setup-OWNED/faction-client" FACTION_SETUP_CAPTURE_DIR="$RUNNER_TEMP/faction322-setup-OWNED/captures" cargo test -p faction-client --features own-home-provider --all-targets --release --locked -- --test-threads=1']
    for job_name, predecessor, title, warm_name, validation_name in [
        ('provider_composed', 'provider', 'Optional composed attachment provider',
         'Warm the selected composed provider source graphs', 'Validate the composed attachment provider'),
        ('own_home_client', 'provider_client', 'Optional own-home attachment client',
         'Warm the selected own-home client source graphs', 'Validate the own-home authenticated attachment client'),
    ]:
        successor = _job(text, job_name)
        require(not re.search(r'^    (?:if|continue-on-error|strategy|permissions|shell):', successor, re.M),
                'successor CI cannot bypass its predecessor or override execution')
        require(re.findall(r'^    needs: (.*)$', successor, re.M) == ['[' + predecessor + ']'],
                'successor CI must require its exact successful predecessor')
        for setting in ['name: ' + title, 'runs-on: ubuntu-24.04', 'timeout-minutes: 15']:
            require(successor.splitlines().count('    ' + setting) == 1, 'successor CI identity/platform/timeout changed')
        expected_names = ['Fetch the public repository revision', warm_name, validation_name]
        if job_name == 'own_home_client':
            expected_names.append(own_name)
        else:
            expected_names.append(SMALL_GET_STEP_NAME)
        require(re.findall(r'^      - name: (.*)$', successor, re.M) == expected_names,
                'successor CI must freshly fetch, warm, qualify and validate only its selected commands')
        successor_fetch = _step(successor, 'Fetch the public repository revision')
        require(successor_fetch == fetch, 'successor CI must freshly fetch the same exact workflow revision')
        successor_warm = _step(successor, warm_name)
        require(successor_warm == client_warm, 'successor CI must independently warm all66 graphs with unchanged tools/resources')
        validate_warm_order(successor)
        validation = _step(successor, validation_name)
        for setting in ['CARGO_BUILD_JOBS: 2', 'RUSTUP_TOOLCHAIN: 1.96.0', 'CARGO_TARGET_DIR: ${{ runner.temp }}/faction-provider']:
            require(validation.splitlines().count('          ' + setting) == 1,
                    'successor CI resource/toolchain environment changed')
        expected = ['python3 tools/check_provider_dependencies.py']
        if job_name == 'provider_composed':
            for feature in ['delegation-verifier', 'operator,delegation-verifier']:
                for operation in ['clippy', 'test']:
                    command = ('cargo ' + operation + ' --manifest-path ' + REL + '/Cargo.toml' +
                               (' --all-targets' if operation == 'clippy' else '') + ' --release --locked --features ' + feature +
                               (' -- -D warnings' if operation == 'clippy' else ' -- --test-threads=1'))
                    expected.append(command)
                    require(text.splitlines().count('          ' + command) == 1,
                            'composed CI validation must run exactly once')
            # Only this exact, reviewed status-capturing step permits shell OR.
            # Existing generic _lines and all profile validation stay unchanged.
            require(_step(successor, SMALL_GET_STEP_NAME) == SMALL_GET_STEP.split('\n', 1)[1],
                    'small Get observation must preserve exact command/status/validator/resources')
        else:
            expected = own_commands
        require(_lines(validation, {'cargo', 'python3', 'umask', 'mkdir', 'printf', 'cp', 'sha256sum', 'env'}) == expected,
                'successor CI must retain its exact moved commands and setup inputs')
    documentation = _job(text, 'documentation')
    require('    needs: [native_mail, provider, provider_operator, provider_verifier_durable, provider_client, provider_composed, own_home_client, bbs_regressions]' in documentation.splitlines()
            and '    if: ${{ always() }}' in documentation.splitlines()
            and not re.search(r'^    (?:continue-on-error|shell):', documentation, re.M),
            'documentation must require all optional job results')
    gate = _step(documentation, 'Require optional native tests')
    for name, job in [('NATIVE_MAIL_RESULT', 'native_mail'), ('PROVIDER_RESULT', 'provider'), ('PROVIDER_OPERATOR_RESULT', 'provider_operator'), ('PROVIDER_VERIFIER_DURABLE_RESULT', 'provider_verifier_durable'), ('PROVIDER_CLIENT_RESULT', 'provider_client'), ('PROVIDER_COMPOSED_RESULT', 'provider_composed'), ('OWN_HOME_CLIENT_RESULT', 'own_home_client'), ('BBS_REGRESSIONS_RESULT', 'bbs_regressions')]:
        require(('          ' + name + ': ${{ needs.' + job + '.result }}') in gate.splitlines(), 'required CI result environment missing')
    require(_lines(gate, {'test'}) == ['test "$NATIVE_MAIL_RESULT" = success', 'test "$PROVIDER_RESULT" = success', 'test "$PROVIDER_OPERATOR_RESULT" = success', 'test "$PROVIDER_VERIFIER_DURABLE_RESULT" = success', 'test "$PROVIDER_CLIENT_RESULT" = success', 'test "$PROVIDER_COMPOSED_RESULT" = success', 'test "$OWN_HOME_CLIENT_RESULT" = success', 'test "$BBS_REGRESSIONS_RESULT" = success'],
            'documentation must fail closed on all optional test results')
    from check_bbs_regressions_ci import validate_ci as validate_bbs_ci
    validate_bbs_ci(text)


def inventory():
    workspace = tomllib.loads((ROOT / 'Cargo.toml').read_text())
    validate_profile(tomllib.loads(MANIFEST.read_text()), workspace)
    from check_retained_ci import reviewed_workflow
    validate_ci(reviewed_workflow())
    product = {'Cargo.toml': workspace}
    for member in workspace['workspace'].get('members', []):
        for path in ROOT.glob(member.rstrip('/') + '/Cargo.toml'):
            product[path.relative_to(ROOT).as_posix()] = tomllib.loads(path.read_text())
    validate_product_edges(product)
    lock = MANIFEST.parent / 'Cargo.lock'
    checks = provider_source_checks(tomllib.loads((ROOT / 'Cargo.lock').read_text()), tomllib.loads(lock.read_text()))
    # An optional manifest edge is not a selected runtime edge. Check all three
    # ordinary product selections on every adopted platform before source review.
    for features in [[], ['faction-client/native-mail'], ['faction-client/network-mail']]:
        for target in TARGETS:
            command = ['cargo', 'metadata', '--locked', '--offline', '--manifest-path', str(ROOT / 'Cargo.toml'),
                       '--format-version', '1', '--filter-platform', target]
            if features:
                command += ['--features', ','.join(features)]
            validate_graph(json.loads(subprocess.check_output(command, text=True)), False)
    root_checks = provider_source_checks(tomllib.loads((ROOT / 'Cargo.lock').read_text()),
                                  tomllib.loads((ROOT / 'Cargo.lock').read_text()))
    profiles = {}; verified = {}
    for profile, features in [('default', []), ('blob-iq', ['blob-iq']),
                              ('durable-policy', ['durable-policy']), ('preparation', ['preparation']),
                              ('operator', ['operator']),
                              ('delegation-records', ['delegation-records']),
                              ('delegation-records,durable-policy', ['delegation-records', 'durable-policy']),
                              ('delegation-services', ['delegation-services']),
                              ('delegation-services,durable-policy', ['delegation-services', 'durable-policy']),
                              ('delegation-services,delegation-records,durable-policy', ['delegation-services', 'delegation-records', 'durable-policy']),
                              ('delegation-issuer', ['delegation-issuer']),
                              ('delegation-issuer,durable-policy', ['delegation-issuer','durable-policy']),
                              ('delegation-wire', ['delegation-wire']),
                              ('delegation-wire,durable-policy', ['delegation-wire','durable-policy']),
                              ('delegation-verifier', ['delegation-verifier']),
                              ('delegation-verifier,durable-policy', ['delegation-verifier','durable-policy']),
                              ('operator,delegation-verifier', ['operator','delegation-verifier']),
                              ('device-provider', ['faction-client/device-provider']),
                              ('own-home-provider', ['faction-client/own-home-provider'])]:
        graphs = {}
        for target in TARGETS:
            selected_manifest = ROOT / 'Cargo.toml' if profile in {'device-provider', 'own-home-provider'} else MANIFEST
            command = ['cargo', 'metadata', '--locked', '--offline', '--manifest-path', str(selected_manifest),
                       '--format-version', '1', '--filter-platform', target]
            if features:
                command += ['--features', ','.join(features)]
            metadata = json.loads(subprocess.check_output(command, text=True))
            if profile in {'device-provider', 'own-home-provider'}:
                validate_graph(metadata, 'own-home-provider' if profile == 'own-home-provider' else True)
            selected_checks = root_checks if profile in {'device-provider', 'own-home-provider'} else checks
            rows = []; local = []
            for package, selected_features in selected_packages(metadata):
                validate_codec_composition(profile, package, selected_features)
                path = Path(package['manifest_path'])
                if package.get('source') is None:
                    local.append(scan_local(package, selected_features, ROOT))
                    continue
                key = (package['name'], package['version'], package['source'])
                require(key in selected_checks, 'selected source missing from qualified lock')
                require('vendored' not in selected_features, 'provider cannot silently vendor OpenSSL')
                row = scan_package(package, selected_features, selected_checks[key])
                if key not in verified:
                    source = path.parent
                    archive = source.parents[2] / 'cache' / source.parent.name / (package['name'] + '-' + package['version'] + '.crate')
                    verified[key] = verify_archive_source(source, archive, selected_checks[key])
                row.update(verified[key]); rows.append(row)
            graphs[target] = dict(registry=sorted(rows, key=lambda package: (package['name'], package['version'])),
                                  local=sorted(local, key=lambda package: package['name']))
        profiles[profile] = dict(selected_features=features, graphs=graphs)
    return json.dumps(dict(schema=4, scope='explicit-provider-embedding',
        root_lock_sha256=digest(ROOT / 'Cargo.lock'), provider_lock_sha256=digest(lock),
        manifest_sha256=digest(MANIFEST), profiles=profiles, upstream_ci_executed=False), indent=2, sort_keys=True) + '\n'



def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--write', action='store_true', help='write only after deliberate selected source/license/features review')
    args = parser.parse_args(); current = inventory()
    if args.write:
        INVENTORY.write_text(current)
        print('Wrote explicit provider source inventory after reviewed preflight.')
    else:
        check_inventory(INVENTORY, current)
        print('Selected Linux/NetBSD/macOS provider sources match existing locked archives and reviewed profiles; no security audit claim.')


if __name__ == '__main__':
    try:
        main()
    except (ValueError, OSError, tarfile.TarError) as error:
        raise SystemExit(str(error)) from None
