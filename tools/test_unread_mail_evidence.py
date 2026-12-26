"""Saved unread/visit evidence must reject incomplete or overstated acceptance."""
from check_retained_ci import reviewed_workflow
import copy,hashlib,json,unittest
from unittest.mock import patch
import check_unread_mail_evidence as check

ACTUAL_VISIT = {
 'independent_registration_pending_and_explicit_approval',
 'actual_home_tcp_refusal_preserves_encrypted_state',
 'local_confirmation_cancel_and_dropped_typeahead_same_ssh',
 'wrong_unlock_and_canceled_unlock_lock_return_same_ssh',
 'bounded_hostile_remote_output_quiescent_during_hidden_prompt',
 'home_outage_history_pending_cursor_exact_same_ssh',
 'explicit_encrypted_tracking_upgrade_and_skip_preserve_unread',
 'explicit_post_body_read_acknowledgement_persists_locally',
 'opt_in_generic_locked_stale_notices_only_at_files',
 'fresh_hidden_unlock_and_locked_return_same_ssh',
 'same_ssh_approved_files_restricted_sftp_review_download',
 'normal_return_to_bbs_and_same_ssh_files_reentry',
 'private_view_ssh_disconnect_fails_closed_without_redial',
 'private_markers_absent_remote_transcript_database_store_logs',
}

class UnreadEvidence(unittest.TestCase):
    def fixture(self):
        def row(names):return dict(result='pass',count=len(names),checks=sorted(names))
        data=dict(schema=1,issues=[216,217],routes={os:dict(unread=row(check.UNREAD),visit=dict(row(ACTUAL_VISIT),same_client_pid=True,same_ssh_pid_until_explicit_disconnect=True,pending_ids_unchanged=True,archive_token_unchanged=True,history_unchanged=True,local_read_upgrade_and_acknowledgement=True,home_outage_canonical_unchanged=True,nonempty_cursor=True,approved_member=True,restricted_sftp=True,payload_bytes=131328,payload_sha256='ab'*32,home_transport_error='Connect',unread_before_ack=1,unread_after_ack=0,remote_disconnect_failed_closed=True,no_automatic_redial=True,terminal_restored=True,privacy_scan=dict(board_files=1,store_files=1,log_files=1,matches=0,symlinks=0),hostile_output=dict(written=4096,maximum=1048576,chunk=32768,writer_finished=True,owned_tty_verified=True))) for os in ['host','netbsd']},runtime=dict(netbsd_mib=1024,ncpu=2),build=dict(compiler_mib=2048,fresh_1g_build=False),teardown={k:True for k in check.TEARDOWN},claims={k:False for k in check.NO_CLAIMS},execution_sources={'current.rs':hashlib.sha256(b'source').hexdigest()},source_stages=[dict(label='actual',files=[dict(path='source-object',sha256=hashlib.sha256(b'source').hexdigest())])],prior_picker_sha256='3f0d85a11e16038da86560293f26a52b5dbb0b6188255fffc38e539c9adf6456')
        for route in data['routes'].values():
            route['visit']['unicode']=False
            route['visit_unicode']=copy.deepcopy(route['visit'])
            route['visit_unicode']['unicode']=True
            route['unconfigured']={'result':'pass','count':3,'graphs':['default','native_only','network']}
        return data
    def test_complete_record_and_actual_source_bytes(self):
        check.validate(self.fixture(),lambda name,digest:b'source')
    def test_missing_native_controls_or_ssh_continuity_reject(self):
        for mutate in [lambda d:d['routes'].pop('netbsd'),lambda d:d['routes']['netbsd']['visit'].update(same_ssh_pid_until_explicit_disconnect=False),lambda d:d['routes']['host']['unread']['checks'].pop()]:
            d=self.fixture();mutate(d)
            with self.assertRaises(AssertionError):check.validate(d,lambda n,h:b'source')
    def test_changed_pending_cursor_private_scan_or_abuse_reject(self):
        for key in ['pending_ids_unchanged','archive_token_unchanged','local_read_upgrade_and_acknowledgement']:
            d=self.fixture();d['routes']['netbsd']['visit'][key]=False
            with self.assertRaises(AssertionError):check.validate(d,lambda n,h:b'source')
        for mutate in [lambda d:d['routes']['host']['visit']['privacy_scan'].update(matches=1),lambda d:d['routes']['host']['visit']['hostile_output'].update(owned_tty_verified=False)]:
            d=self.fixture();mutate(d)
            with self.assertRaises(AssertionError):check.validate(d,lambda n,h:b'source')
    def test_source_substitution_and_escaped_paths_reject(self):
        with self.assertRaises(AssertionError):check.validate(self.fixture(),lambda n,h:b'wrong')
        d=self.fixture();d['execution_sources']={'../outside':hashlib.sha256(b'source').hexdigest()}
        with self.assertRaises(AssertionError):check.validate(d,lambda n,h:b'source')
    def test_cleanup_resource_claim_and_result_tamper_reject(self):
        for mutate in [lambda d:d['teardown'].update(ports_closed=False),lambda d:d['build'].update(fresh_1g_build=True),lambda d:d['claims'].update(background_polling=True),lambda d:d['runtime'].update(netbsd_mib=2048)]:
            d=self.fixture();mutate(d)
            with self.assertRaises(AssertionError):check.validate(d,lambda n,h:b'source')
        raw=json.dumps(self.fixture()).encode()
        with patch.object(check,'RECORD_SHA256',hashlib.sha256(raw).hexdigest()):
            self.assertEqual(check.load_record(raw)['issues'],[216,217])
            with self.assertRaises(AssertionError):check.load_record(raw+b' ')
    def test_classic_unicode_and_unconfigured_controls_are_not_optional(self):
        data=self.fixture()
        # The two rendering journeys and all three feature graphs are separate
        # observations; a classic-only record must not claim the full batch.
        for route in data['routes'].values():
            route['visit']['unicode']=False
            route['visit_unicode']=copy.deepcopy(route['visit'])
            route['visit_unicode']['unicode']=True
            route['unconfigured']={'result':'pass','count':3,'graphs':['default','native_only','network']}
        check.validate(data,lambda n,h:b'source')
        for field in ['visit_unicode','unconfigured']:
            bad=copy.deepcopy(data);bad['routes']['netbsd'].pop(field)
            with self.assertRaises(AssertionError):check.validate(bad,lambda n,h:b'source')
        bad=copy.deepcopy(data);bad['routes']['host']['visit_unicode']['unicode']=False
        with self.assertRaises(AssertionError):check.validate(bad,lambda n,h:b'source')
    def test_required_ci_includes_the_real_unread_probe(self):
        workflow=reviewed_workflow()
        self.assertIn('python3 tools/probe_unread_mail.py --client',workflow)
        self.assertIn('python3 tools/check_unread_mail_evidence.py',workflow)
if __name__=='__main__':unittest.main()
