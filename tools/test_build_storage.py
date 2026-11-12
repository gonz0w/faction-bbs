"""Tiny synthetic storage preflight tests; never run a compiler or VM."""
import contextlib
import importlib
import io
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import build_isolation


class BuildEntryTests(unittest.TestCase):
    def test_low_space_refuses_before_native_compiler(self):
        with tempfile.TemporaryDirectory(prefix='faction-storage-owned-') as tmp:
            out, target = Path(tmp)/'out', Path(tmp)/'target'
            def run(argv, **kwargs):
                if argv[0] == 'git':
                    if 'worktree' in argv:
                        return subprocess.CompletedProcess(argv, 0, stdout=b'worktree '+os.fsencode(tmp)+b'\0\0')
                    return subprocess.CompletedProcess(argv, 0, stdout=b'Cargo.toml\0')
                raise AssertionError('compiler called despite exhausted capacity')
            with patch('sys.argv', ['build_isolation.py', '--output-dir', str(out), '--target-dir', str(target)]), patch.object(build_isolation.sys, 'platform', 'netbsd'), patch.object(build_isolation.shutil, 'disk_usage', return_value=__import__('collections').namedtuple('Usage','total used free')(100,100,0)), patch.object(build_isolation.subprocess, 'run', side_effect=run):
                with self.assertRaisesRegex(SystemExit, 'storage'):
                    build_isolation.main()
            self.assertFalse(out.exists(), 'preflight must precede output mkdir')
            self.assertFalse(target.exists())


    def test_nested_output_symlink_refuses_before_compiler(self):
        with tempfile.TemporaryDirectory(prefix='faction-storage-owned-') as tmp:
            root=Path(tmp);out=root/'out';target=root/'target';external=root/'external'
            target.mkdir();external.mkdir();(external/'input').write_bytes(b'keep')
            (target/'release').symlink_to(external,target_is_directory=True)
            def run(argv, **kwargs):
                if argv[0]=='git':
                    raw=b'worktree '+os.fsencode(root)+b'\0\0' if 'worktree' in argv else b'Cargo.toml\0'
                    return subprocess.CompletedProcess(argv,0,stdout=raw)
                raise AssertionError('compiler followed an unmeasured output symlink')
            with patch('sys.argv',['build_isolation.py','--output-dir',str(out),'--target-dir',str(target)]), patch.object(build_isolation.sys,'platform','netbsd'), patch.object(build_isolation.shutil,'disk_usage',return_value=__import__('collections').namedtuple('Usage','total used free')(10**15,0,10**15)), patch.object(build_isolation.subprocess,'run',side_effect=run):
                with self.assertRaisesRegex(SystemExit,'symlink'):
                    build_isolation.main()
            self.assertFalse(out.exists())
            self.assertEqual((external/'input').read_bytes(),b'keep')

    def test_success_preserves_cc_and_explicit_cargo_target(self):
        with tempfile.TemporaryDirectory(prefix='faction-storage-owned-') as tmp:
            out, target = Path(tmp)/'out', Path(tmp)/'cargo-output'
            calls=[]
            def run(argv, **kwargs):
                calls.append(argv)
                if argv[0]=='cargo':
                    binary=target/'release/faction-service';binary.parent.mkdir(parents=True)
                    binary.write_bytes(b'mocked service')
                else:
                    Path(argv[argv.index('-o')+1]).write_bytes(b'mocked native bytes')
            with patch('sys.argv',['build_isolation.py','--output-dir',str(out),'--target-dir',str(target)]), patch.object(build_isolation.sys,'platform','netbsd'), patch.object(build_isolation,'require_capacity') as guard, patch.object(build_isolation.subprocess,'run',side_effect=run), contextlib.redirect_stdout(io.StringIO()):
                build_isolation.main()
            guard.assert_called_once()
            self.assertEqual(guard.call_args.args[1],[out.resolve(),target.resolve()])
            cargo=next(call for call in calls if call[0]=='cargo')
            self.assertEqual(cargo[cargo.index('--target-dir')+1],str(target.resolve()))
            self.assertEqual((out/'faction-service').read_bytes(),b'mocked service')
            self.assertEqual(len(calls),3)


class CapacityTests(unittest.TestCase):
    def setUp(self):
        self.storage = importlib.import_module('build_storage')

    def test_aggregate_budget_across_filesystems(self):
        s=self.storage
        with patch.object(s, 'output_roots', return_value=[Path('/one'), Path('/two')]), patch.object(s, 'measure', side_effect=[(1,7,1000),(2,6,1000)]):
            with self.assertRaisesRegex(ValueError, 'aggregate'):
                s.preflight(Path('/repo'), [Path('/one')], budget=20, peak=8, reserve=1)

    def test_each_filesystem_keeps_full_reserve_and_peak(self):
        s=self.storage
        with patch.object(s, 'output_roots', return_value=[Path('/one'),Path('/two')]), patch.object(s, 'measure', side_effect=[(1,1,1000),(2,1,10)]):
            with self.assertRaisesRegex(ValueError, 'reserve'):
                s.preflight(Path('/repo'), [Path('/one')], budget=20, peak=8, reserve=3)

    def test_pass_and_positive_limits(self):
        s=self.storage
        with patch.object(s, 'output_roots', return_value=[Path('/one')]), patch.object(s, 'measure', return_value=(1,2,1000)), contextlib.redirect_stdout(io.StringIO()):
            s.preflight(Path('/repo'),[Path('/one')],budget=20,peak=8,reserve=3)
            for key in ('budget','peak','reserve'):
                args=dict(budget=20,peak=8,reserve=3);args[key]=0
                with self.assertRaises(ValueError):s.preflight(Path('/repo'),[Path('/one')],**args)

    def test_missing_output_measures_ancestor_free_not_ancestor_contents(self):
        with tempfile.TemporaryDirectory(prefix='faction-storage-owned-') as tmp:
            root=Path(tmp);(root/'input').write_bytes(b'preserved input')
            with patch.object(self.storage.shutil, 'disk_usage', return_value=__import__('collections').namedtuple('Usage','total used free')(100,20,80)):
                dev,used,free=self.storage.measure(root/'new'/'target')
            self.assertEqual((dev,used,free),(root.stat().st_dev,0,80))
            self.assertEqual((root/'input').read_bytes(),b'preserved input')
            self.assertFalse((root/'new').exists())

    def test_registered_worktrees_external_and_overlapping_roots(self):
        s=self.storage
        with tempfile.TemporaryDirectory(prefix='faction-storage-owned-') as tmp:
            root=Path(tmp);repo=root/'repo';other=root/'other';repo.mkdir();other.mkdir()
            (repo/'target').mkdir();(other/'target').mkdir();(other/'experiments/x').mkdir(parents=True)
            def git(_root,*args):
                if args[0]=='worktree':return b'worktree '+os.fsencode(repo)+b'\0\0worktree '+os.fsencode(other)+b'\0\0worktree '+os.fsencode(root/'stale')+b'\0prunable gone\0\0'
                return b'Cargo.toml\0experiments/x/Cargo.toml\0'
            with patch.object(s, 'git_output', side_effect=git):
                roots=s.output_roots(repo,[root/'external',repo/'target'/'nested'])
            self.assertIn((root/'external').resolve(), roots)
            self.assertIn((other/'target').resolve(), roots)
            self.assertNotIn((repo/'target'/'nested').resolve(), roots)
            self.assertIn((other/'experiments/x/target').resolve(), roots)

    def test_allocated_deduplicates_inode_and_symlink_root_resolves(self):
        s=self.storage
        with tempfile.TemporaryDirectory(prefix='faction-storage-owned-') as tmp:
            root=Path(tmp);out=root/'out';out.mkdir();(out/'data').write_bytes(b'x'*8192);os.link(out/'data',out/'hardlink');(root/'alias').symlink_to(out,target_is_directory=True)
            dev,used,_=s.measure(out)
            self.assertGreaterEqual(used,8192)
            self.assertEqual(used,out.stat().st_blocks*512+(out/'data').stat().st_blocks*512)
            with patch.object(s,'git_output',return_value=b'worktree '+os.fsencode(root)+b'\0\0'):
                roots=s.output_roots(root,[out,root/'alias'])
            self.assertEqual(roots.count(out.resolve()),1)

    def test_unmeasurable_root_refuses(self):
        s=self.storage
        with patch.object(s, 'output_roots', return_value=[Path('/bad')]), patch.object(s, 'measure', side_effect=PermissionError('unreadable')):
            with self.assertRaises(OSError):s.preflight(Path('/repo'), [Path('/bad')])


if __name__=='__main__':unittest.main()
