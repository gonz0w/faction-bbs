"""Build the #579 member adapter with an isolated copy of the offline receipt model."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess

from reader import require


def stage(root, live=False, idle=False, member_input=False, member_output=False, member_tls=False,
          reader_tls=False, followup=False, binding=False, bound_reader=False, local_followup=False,
          reply_consent=False, deliver_reply=False):
    require(not deliver_reply or (live and not reply_consent), "dedicated delivery trial required")
    reply_consent = reply_consent or deliver_reply
    require(not reply_consent or (live and not local_followup), "dedicated consent trial required")
    local_followup = local_followup or reply_consent
    require(not local_followup or (live and not bound_reader), "dedicated local followup required")
    bound_reader = bound_reader or local_followup
    require(not bound_reader or (live and not followup), "dedicated bound reader required")
    followup = followup or bound_reader
    require(not (binding and live), "receipt binding is offline only")
    require(not followup or (live and not reader_tls), "dedicated followup target required")
    reader_tls = reader_tls or followup
    require(not reader_tls or (live and not member_tls), "separate reader TLS trial required")
    member_tls = member_tls or reader_tls
    require(not member_tls or (live and not (idle or member_input or member_output)),
            "member TLS requires a dedicated native trial")
    require(not (idle or member_input or member_output) or live, "idle requires the native carrier")
    issue = next(n for flag, n in ((deliver_reply, 611), (reply_consent, 609), (local_followup, 607), (bound_reader, 605),
                 (binding, 603), (followup, 601), (reader_tls, 599), (member_tls, 593),
                 (member_output, 587), (member_input, 585), (idle, 583), (live, 581),
                 (True, 579)) if flag)
    marker = f'{issue}\n'.encode()
    require(root.resolve() == root and not root.stat().st_mode & 0o077
            and (root / 'OWNED').is_file() and (root / 'OWNED').read_bytes() == marker,
            'matching private target required')
    here = Path(__file__).resolve().parent
    tests = here.parents[1] / 'crates/faction-core/tests'
    source = tests / 'article_session'
    src = root / 'source'
    src.mkdir(mode=0o700)
    for path in source.glob('*.rs'):
        shutil.copyfile(path, src / path.name)
    for name in ('adapter.rs', 'tests.rs', 'invited.rs'):
        shutil.copyfile(here / name, src / name)
    if binding or bound_reader:
        shutil.copyfile(here / 'binding.rs', src / 'binding.rs')
        with (src / 'invited.rs').open('a') as out:
            out.write('\n#[path = "binding.rs"]\nmod binding;\n')
    if reply_consent:
        shutil.copyfile(here / 'reply_consent.rs', src / 'reply_consent.rs')
        with (src / 'invited.rs').open('a') as out:
            out.write('\n#[path = "reply_consent.rs"]\nmod reply_consent;\n')
    if deliver_reply:
        shutil.copyfile(here / 'reply_delivery.rs', src / 'reply_delivery.rs')
        with (src / 'invited.rs').open('a') as out:
            out.write('\n#[path = "reply_delivery.rs"]\nmod reply_delivery;\n')
    if member_tls:
        shutil.copyfile(here / 'member_tls.rs', src / 'member_tls.rs')
        with (src / 'tests.rs').open('a') as out:
            out.write('\n#[path = "member_tls.rs"]\nmod member_tls;\n')
    if reader_tls:
        shutil.copyfile(here / 'reader_tls.rs', src / 'reader_tls.rs')
        with (src / 'member_tls.rs').open('a') as out:
            out.write('\n#[path = "reader_tls.rs"]\nmod reader_tls;\n')
    if followup:
        shutil.copyfile(here / 'followup.rs', src / 'followup.rs')
        with (src / 'reader_tls.rs').open('a') as out:
            out.write('\n#[path = "followup.rs"]\nmod followup;\n')
    if local_followup:
        shutil.copyfile(here / 'local_followup.rs', src / 'local_followup.rs')
        with (src / 'followup.rs').open('a') as out:
            out.write('\n#[path = "local_followup.rs"]\nmod local_followup;\n')
    if live:
        shutil.copyfile(here / 'link.rs', src / 'link.rs')
        with (src / 'single.rs').open('a') as out:
            out.write('\n#[path = "single_tls.rs"]\nmod native;\n')
        with (src / 'single_tls.rs').open('a') as out:
            out.write('\n#[path = "link.rs"]\nmod link;\npub(super) use link::Link;\n')
    # Expose only the test receipt wrapper through the model's private modules.
    for parent, child in [('model', 'independent'), ('independent', 'endpoint'),
                          ('endpoint', 'single'), ('single', 'invited')]:
        with (src / (parent + '.rs')).open('a') as out:
            if child == 'invited':
                out.write('\n#[path = "invited.rs"]\nmod invited;\n')
            out.write(f'\npub(crate) use {child}::Receipt;\n')
            if live:
                out.write(f'pub(crate) use {child}::rejected_peer;\n')
    root_text = (tests / 'article_session.rs').read_text()
    (src / 'lib.rs').write_text(root_text.replace('article_session/model.rs', 'model.rs') + '''
mod adapter;

#[test]
#[ignore = "requires the isolated member reader driver"]
fn serve() {
    adapter::run().unwrap();
}
''')
    return src


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--target', type=Path, required=True)
    parser.add_argument('--peer-tls', action='store_true', help='build the #581 private carrier tests')
    parser.add_argument('--idle', action='store_true', help='build the #583 native idle trial')
    parser.add_argument('--member-input', action='store_true', help='build the #585 timed input trial')
    parser.add_argument('--member-output', action='store_true', help='build the #587 stalled output trial')
    parser.add_argument('--member-tls', action='store_true', help='build the #593 native member TLS trial')
    parser.add_argument('--reader-tls', action='store_true', help='build the #599 ordinary reader trial')
    parser.add_argument('--followup', action='store_true', help='build the #601 rejecting reply trial')
    parser.add_argument('--binding', action='store_true', help='build the #603 offline reference tests')
    parser.add_argument("--bound-reader", action="store_true", help="build the #605 reader trial")
    parser.add_argument("--local-followup", action="store_true", help="build the #607 local posting trial")
    parser.add_argument("--reply-consent", action="store_true", help="build the #609 author decision trial")
    parser.add_argument("--deliver-reply", action="store_true", help="build the #611 invited reply trial")
    args = parser.parse_args()
    consent = args.reply_consent or args.deliver_reply
    local = args.local_followup or consent
    live = (local or args.bound_reader or args.followup or args.reader_tls or args.member_tls
            or args.peer_tls or args.idle or args.member_input or args.member_output)
    os.umask(0o077)
    root = args.target.absolute()
    src = stage(root, live, args.idle, args.member_input, args.member_output, args.member_tls, args.reader_tls,
                args.followup, args.binding, args.bound_reader, args.local_followup, args.reply_consent, args.deliver_reply)
    output = root / 'rust/release'
    command = ['rustc', '+1.96.0', '--edition=2024', '--test', '--cfg', 'invited',
               '-D', 'warnings', '-O', str(src / 'lib.rs'), '-L', 'dependency=' + str(output / 'deps')]
    for name in ('faction_core', 'faction_articles'):
        command += ['--extern', name + '=' + str(output / ('lib' + name + '.rlib'))]
    if args.deliver_reply:
        command += ['--cfg', 'deliver_reply']
    if consent:
        command += ['--cfg', 'reply_consent']
    if local:
        command += ['--cfg', 'local_followup']
    if args.bound_reader or local:
        command += ['--cfg', 'bound_reader']
    if args.followup or args.bound_reader or local:
        command += ['--cfg', 'followup']
    if live:
        command += ['--cfg', 'peer_tls', '--extern', 'openssl=' + str(output / 'libopenssl.rlib'),
                    '-L', 'native=' + str(Path(os.environ['OPENSSL_DIR']) / 'lib')]
    subprocess.run(command + ['-o', root / 'adapter/member-news'], check=True, timeout=120)


if __name__ == '__main__':
    main()
