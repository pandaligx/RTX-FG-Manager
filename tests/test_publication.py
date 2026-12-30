"""Release mirror rejects incomplete/tampered assets before any upload."""
import hashlib,json,runpy,tempfile,unittest,io,os,subprocess,re
from unittest.mock import patch,Mock
from urllib.error import HTTPError
from pathlib import Path
ROOT=Path(__file__).resolve().parents[1]
mirror=runpy.run_path(str(ROOT/'.github/scripts/mirror_gitee.py'))


def current_source_export_files():
    """Read the exporter's explicit inputs without invoking PowerShell or Git.

    Keep this test reader narrow: literal Add-File lists, extension-limited
    Add-Tree lists, top-level Rust tests, and the named catalog fixtures only.
    A new exporter construct must be reviewed here instead of allowing an
    unrestricted recursive scan of the maintainer workspace.
    """
    script = (ROOT / 'tools/export-source.ps1').read_text(encoding='utf-8-sig')
    files = set()
    lists = re.findall(
        r'foreach \(\$name in @\(([^)]*)\)\) \{ Add-File \$name(?: \$false)? \}', script)
    if len(lists) != 8:
        raise AssertionError('Review the source exporter Add-File list structure')
    for group in lists:
        files.update(re.findall(r"'([^']+)'", group))
    # This list uses relative names. Do not silently absorb it into the
    # following list of full paths and skip the translated patch sources.
    menu = re.search(
        r'foreach \(\$name in @\(([^)]*)\)\) \{\s+Add-File "packaging/optiscaler-menu-zh-CN/\$name"\s+\}',
        script)
    if not menu:
        raise AssertionError('Review the OptiScaler menu export list')
    files.update('packaging/optiscaler-menu-zh-CN/' + name
                 for name in re.findall(r"'([^']+)'", menu.group(1)))
    files.update(re.findall(r"Add-File '([^']+)'", script))
    trees = re.findall(r"Add-Tree '([^']+)' @\(([^)]*)\)", script)
    if len(trees) != 19:
        raise AssertionError('Review the source exporter Add-Tree structure')
    for directory, group in trees:
        extensions = set(re.findall(r"'([^']+)'", group))
        files.update(p.relative_to(ROOT).as_posix()
                     for p in (ROOT / directory).rglob('*')
                     if p.is_file() and p.suffix.lower() in extensions
                     and not (directory == 'community/public' and p.relative_to(ROOT / directory).parts[0] == 'help'))
    files.update(p.relative_to(ROOT).as_posix() for p in (ROOT / 'tests').glob('*.rs'))
    fixture_list = re.search(r'foreach \(\$version in @\(([^)]*)\)\)', script)
    if not fixture_list:
        raise AssertionError('Review the source exporter catalog fixture structure')
    for version in re.findall(r"'([^']+)'", fixture_list.group(1)):
        files.update(p.relative_to(ROOT).as_posix()
                     for p in (ROOT / 'tests/fixtures' / ('catalog' + version)).rglob('*.json')
                     if p.is_file())
    # The exporter permits optional documentation and cloud inputs to be absent.
    return sorted(path for path in files if (ROOT / path).is_file())


class SourceAllowlistTests(unittest.TestCase):
    def assert_patch_compatible(self, offline, live):
        # A cloud hotfix can lead the embedded offline copy. The installed
        # filenames, loaders and backends must still fit the existing manager.
        def layout(packages):
            return [(p['proxy'], tuple(p['backends']), p.get('component', False),
                     tuple(sorted(f['name'] for f in p['files']))) for p in packages]

        def newest(packages):
            versions = []
            for p in packages:
                if not p.get('component'):
                    self.assertRegex(p['version'], r'^[0-9]{1,4}\.[0-9]{1,4}\.[0-9]{1,4}$')
                    versions.append(tuple(map(int, p['version'].split('.'))))
            self.assertTrue(versions)
            return max(versions)

        self.assertCountEqual(layout(live), layout(offline))
        self.assertGreaterEqual(newest(live), newest(offline))

    def test_live_catalog_allows_compatible_hotfix_but_not_changed_layout_or_downgrade(self):
        old = dict(version='2.5.0', proxy='version.dll', backends=['encore'],
                   files=[{'name': 'version.dll'}, {'name': 'rtx-encore.jsonc'}])
        new = {**old, 'version': '2.5.1', 'archive': 'new.zip'}
        self.assert_patch_compatible([old], [new])
        for change in (dict(version='2.4.9'), dict(proxy='dxgi.dll'), dict(files=old['files'][:1]),
                       dict(backends=['other']), dict(component=True)):
            with self.subTest(change=change), self.assertRaises(AssertionError):
                self.assert_patch_compatible([old], [{**new, **change}])

    def test_live_catalog_keeps_every_bundled_scheme_and_archive(self):
        bundled = json.loads((ROOT / 'rust/cloud-catalog.json').read_text('utf-8-sig'))
        compact = json.loads((ROOT / 'cloud/bundles/catalog.json').read_text('utf-8-sig'))
        self.assertRegex(compact['revision'], r'^bundles-[0-9a-f]{20}$')
        raw = (ROOT / 'cloud/bundles/indexes' / (compact['revision'] + '.json')).read_bytes()
        self.assertEqual((len(raw), hashlib.sha256(raw).hexdigest()),
                         (compact['index']['bytes'], compact['index']['sha256']))
        self.assertLessEqual(len(raw), 1024 * 1024)
        index = json.loads(raw)
        self.assertIn(index['schema'], (1, 2))
        self.assertTrue(0 < len(index['packages']) <= 256)
        version = re.search(r'^version = "([\d.]+)"', (ROOT / 'Cargo.toml').read_text('utf-8'), re.M).group(1)
        def version_tuple(value):
            self.assertRegex(value, r'^[0-9]{1,4}\.[0-9]{1,4}\.[0-9]{1,4}$')
            return tuple(map(int, value.split('.')))

        schemes = {scheme['id']: scheme for scheme in compact['schemes']}
        self.assertTrue(0 < len(schemes) <= 32)
        self.assertEqual(len(schemes), len(compact['schemes']))
        self.assertIn(compact['default_scheme'], schemes)
        self.assertEqual({p['scheme_id'] for p in index['packages']}, set(schemes))
        self.assertEqual(set(schemes), set(bundled['scheme_policies']))
        for restored in ('rtxfg-0.3.5-dx12-vulkan', 'rtxfg-0.4.1-dx12-vulkan'):
            self.assertEqual(schemes[restored]['min_manager_version'], '4.3.60')
            self.assertNotEqual(restored, compact['default_scheme'])
        for scheme_id in schemes:
            policy = bundled['scheme_policies'][scheme_id]
            with self.subTest(scheme=scheme_id):
                archives = {package['archive'] for package in bundled['packages']
                            if package['scheme_id'] == scheme_id}
                scheme = schemes[scheme_id]
                base = set(scheme['archives'])
                self.assertTrue(base)
                current = base
                declared = base.copy()
                baseline = version_tuple(scheme['min_manager_version'])
                selected = baseline
                seen = {baseline}
                releases = ([scheme['release']] if 'release' in scheme else []) + scheme.get('releases', [])
                for release in releases:
                    newer = set(release['archives'])
                    minimum = version_tuple(release['min_manager_version'])
                    self.assertTrue(base and newer)
                    self.assertGreater(minimum, baseline)
                    self.assertNotIn(minimum, seen)
                    seen.add(minimum)
                    declared.update(newer)
                    if selected < minimum <= version_tuple(version):
                        selected, current = minimum, newer
                # An older cloud-only release is selectable without ever
                # becoming the default for a client on either update channel.
                previous = scheme.get('history', [])
                self.assertLessEqual(len(previous), 64)
                self.assertEqual(len({v['archive'] for v in previous}), len(previous))
                for item in previous:
                    self.assertGreaterEqual(version_tuple(item['min_manager_version']), (4, 3, 60))
                    name = item['archive']
                    self.assertNotIn(name, current)
                    members = [p for p in index['packages'] if p['archive'] == name]
                    self.assertTrue(members and not members[0].get('component'))
                    self.assertEqual({p['scheme_id'] for p in members}, {scheme_id})
                    self.assertEqual(len({(p['sha256'], p['bytes']) for p in members}), 1)
                    declared.add(name)
                if current != archives:
                    self.assertNotEqual(compact['revision'], bundled['revision'])
                    live = [p for p in index['packages'] if p['scheme_id'] == scheme_id
                            and p['archive'] in current]
                    offline = [p for p in bundled['packages'] if p['scheme_id'] == scheme_id]
                    self.assert_patch_compatible(offline, live)
                expected_profile = scheme['profile']
                if scheme_id in ('upstream-0.3.5-310-9', 'pipo-sm86-10'):
                    # The compact base is also read by managers released before 0.4.3.
                    self.assertEqual(expected_profile, 'upstream041')
                    selected_versions = {p['version'].split('+', 1)[0] for p in index['packages']
                                         if p['archive'] in current and not p.get('component')}
                    self.assertEqual(len(selected_versions), 1)
                    if version_tuple(selected_versions.pop()) >= (0, 4, 3):
                        expected_profile = 'upstream043'
                if scheme_id == 'rtxfg-0.4.1-dx12-vulkan':
                    self.assertEqual(expected_profile, 'upstream043')
                    self.assertTrue(all(p['version'] == '0.4.3' for p in index['packages']
                                        if p['archive'] in current and not p.get('component')))
                self.assertEqual(expected_profile, policy['parameter_profile'])
                indexed = {p['archive'] for p in index['packages'] if p['scheme_id'] == scheme_id}
                self.assertEqual(declared, indexed, 'Both current and fallback archives must be downloadable')

    def test_current_reviewed_export_is_accepted_by_the_source_mirror(self):
        files = current_source_export_files()
        for required in ('Cargo.toml', 'Cargo.lock', 'rust/src/ui_themes.rs',
                         'app/assets/profile-bilibili.jpg', 'app/assets/profile-douyin.jpg',
                         'app/assets/profile-heybox.jpg',
                         'rust/assets/support/alipay.jpg', 'rust/assets/support/wechat.jpg',
                         '.github/workflows/build-linux.yml', 'packaging/AppRun',
                         'packaging/build-appimage.sh', 'packaging/rtx-fg-manager.desktop',
                         'packaging/rtx-fg-manager.png',
                         'vendor/gpui_fast_windows/Cargo.toml',
                         'vendor/gpui_fast_windows/Cargo.toml.orig',
                         'vendor/gpui_fast_windows/LICENSE',
                         'vendor/gpui_fast_windows/build.rs',
                         'vendor/gpui_fast_windows/resources/gpui.manifest.xml',
                         'vendor/gpui_fast_windows/resources/gpui.rc',
                         'vendor/gpui_fast_windows/src/fast/composition.rs',
                         'vendor/gpui_fast_windows/src/color_text_raster.hlsl',
                         'vendor/gpui_fast_wgpu/Cargo.toml', 'vendor/gpui_fast_wgpu/LICENSE',
                         'vendor/gpui_fast_wgpu/src/wgpu_context.rs',
                         'vendor/gpui_fast_wgpu/src/fast/wgpu_context.rs',
                         'vendor/gpui_fast_wgpu/src/fast/layers/composite.rs',
                         'vendor/gpui_fast_wgpu/src/shaders.wgsl',
                         'rust/assets/themes/catppuccin.json',
                         'rust/assets/themes/LICENSE-APACHE',
                         'rust/assets/licenses/GPUI-FAST-LICENSE',
                         'rust/assets/encore-defaults.jsonc',
                         'rust/assets/encore-fields.json',
                         'rust/assets/game-names.json', 'cloud/game-names.json',
                         'rust/assets/game-labels.json', 'cloud/game-names-v3.json',
                         'tools/build_game_names.py', 'docs/game-names.md',
                         'tools/game-name-overrides.json', 'tests/test_game_names.py',
                         '.github/workflows/update-game-names.yml',
                         'tools/sync_runtimes.py', 'tests/test_runtime_sync.py',
                         '.github/workflows/sync-runtimes.yml',
                         'docs/runtime-sync.md', 'cloud/runtime-catalog.json',
                         'tests/test_encore_cloud.py',
                         'tests/v429_encore_cloud.rs',
                         'recommendations/src/api.mjs', 'recommendations/Dockerfile',
                         'recommendations/src/discover.mjs', 'recommendations/src/game-icons.mjs',
                         'rust/src/ui_discover.rs', 'rust/src/recommendations/game_icons.rs',
                         'rust/assets/optiscaler-sr-rr.json', 'tools/package_optiscaler_accel.py',
                         'packaging/optiscaler-menu-zh-CN/optiscaler-0.10.11.patch',
                         'packaging/optiscaler-menu-zh-CN/optiscaler-0.10.16.patch',
                         'packaging/optiscaler-menu-zh-CN/optiscaler-0.10.17.patch',
                         'packaging/optiscaler-menu-zh-CN/optiscaler-0.10.18.patch',
                         'packaging/optiscaler-menu-zh-CN/optiscaler-0.10.19.patch',
                         'rust/assets/optiscaler-sr-rr-0.10.17.json',
                         'tools/package_mfg_180.py',
                         'tools/package_mfg_menu.py',
                         'packaging/optiscaler-menu-zh-CN/MfgMenuLanguage.h',
                         'packaging/optiscaler-menu-zh-CN/patch_mfg_host.py',
                         'packaging/optiscaler-menu-zh-CN/verify_mfg_menu.cpp',
                         'rust/assets/mfg-optiscaler-menu-180.json',
                         'rust/assets/mfg-optiscaler-menu-181.json',
                         'rust/src/rtxmfg/sharing.rs',
                         'recommendations/tests/mfg-asi-roundtrip.mjs',
                         'rust/assets/support/starry-pumpkin.png',
                         'recommendations/src/presets.mjs',
                         'recommendations/src/preset-contracts.json',
                         'recommendations/config.example', 'recommendations/NODEMAILER-LICENSE'):
            self.assertIn(required, files)
        self.assertEqual(sum(path.startswith('rust/assets/themes/') and path.endswith('.json')
                             for path in files), 21)
        for path in files:
            with self.subTest(path=path):
                self.assertTrue(mirror['allowed_source'](path), path)
                mirror['validate_content'](path, (ROOT / path).read_bytes())

    def test_build_runs_exported_offline_cloud_protocol_tests(self):
        workflow = (ROOT / '.github/workflows/build.yml').read_text(encoding='utf-8-sig')
        self.assertIn('python -B tools/cloud_release.py self-test', workflow)
        self.assertIn('python -B -m unittest discover -s tests -p test_encore_cloud.py -v', workflow)
        self.assertIn('python -B -m unittest discover -s tests -p test_publication.py -v', workflow)

    def test_current_vendor_resources_and_catalog_fixtures_are_allowed(self):
        for path in ('vendor/gpui_fast_windows/resources/app.rc',
                     'vendor/gpui_fast_windows/resources/app.xml',
                     'vendor/gpui_fast_windows/resources/app.manifest',
                     'vendor/gpui_fast_windows/resources/app.ico',
                     'tests/fixtures/catalog425/catalog.json'):
            self.assertTrue(mirror['allowed_source'](path), path)

    def test_obsolete_vendor_and_private_inputs_stay_rejected(self):
        for path in ('vendor/gpui_windows/Cargo.toml',
                     'packaging/private.key', 'packaging/private.exe',
                     'packaging/../development/private.rs',
                     'vendor/gpui_windows/src/window.rs',
                     'vendor/sum_tree/Cargo.toml', 'vendor/sum_tree/src/sum_tree.rs',
                     'vendor/gpui_fast_windows/src/private.exe',
                     'vendor/gpui_fast_windows/resources/private.dll',
                     'vendor/gpui_fast_windows/resources/private.pfx',
                     'rust/assets/themes/.env', 'rust/assets/themes/private.key',
                     'rust/assets/themes/../../development/private.rs',
                     'rust/assets/licenses/UNREVIEWED-LICENSE',
                     'development/gpui-fast-upgrade/license-review.md',
                     'payloads/version.dll', 'log/game.txt', 'rust/native/probe.cpp',
                     'AGENTS.md', 'agent.md', 'RELEASE_WORKFLOW.md',
                     'tests/fixtures/catalog999/private.json',
                     'recommendations/.env', 'recommendations/data/recommendations.sqlite',
                     'recommendations/node_modules/nodemailer/package.json',
                     'recommendations/backups/backup.json'):
            self.assertFalse(mirror['allowed_source'](path), path)


class PublicationTests(unittest.TestCase):
    def test_release_inventory_reuses_bounded_publisher_reads_but_never_uploads_exe(self):
        publisher = Mock()
        publisher.api.return_value = {'id': 7}
        with patch.dict(mirror['publication_helpers'](), {'Publisher': lambda: publisher}):
            self.assertEqual(mirror['api']('/releases/latest'), {'id': 7})
            publisher.api.assert_called_once_with('gitee', '/releases/latest')
            with self.assertRaisesRegex(RuntimeError, 'EXE upload from Actions is prohibited'):
                mirror['api']('/releases/7/attach_files', {}, Path('signed.exe'))
            publisher.api.assert_called_once()

    def test_api_writes_do_not_follow_redirects(self):
        handler=mirror['NoApiRedirect']()
        self.assertIsNone(handler.redirect_request(None,None,302,'',{},'https://example.org/'))

    def test_static_readback_only_allows_the_exact_github_repository_file(self):
        function = mirror['verify_remote']
        with tempfile.TemporaryDirectory() as folder:
            expected = Path(folder) / 'update.json'
            expected.write_bytes(b'{}')
            for url in ('https://raw.githubusercontent.com/other/repo/main/update.json',
                        'https://raw.githubusercontent.com/pandaligx/RTX-FG-Manager/main/other.json',
                        'http://raw.githubusercontent.com/pandaligx/RTX-FG-Manager/main/update.json'):
                with self.assertRaisesRegex(RuntimeError, 'Unsafe mirror asset URL'):
                    function(url, expected)
            response = io.BytesIO(b'{}')
            response.url = 'https://raw.githubusercontent.com/pandaligx/RTX-FG-Manager/main/update.json'
            response.status = 200
            response.headers = {}
            with patch('urllib.request.OpenerDirector.open', return_value=response):
                function(response.url, expected)

    def test_static_pointer_is_monotonic_and_rejects_same_version_replacement(self):
        def data(version='4.2.6', digest='a' * 64):
            return json.dumps(dict(schema=1, version=version, file=f'RTXManager-v{version}-x64.exe',
                                   bytes=32000000, sha256=digest)).encode()
        action = mirror['static_update_action']
        self.assertEqual(action(None, data()), 'advance')
        self.assertEqual(action(data(), data()), 'current')
        self.assertEqual(action(data(), data('4.2.7')), 'advance')
        self.assertEqual(action(data('4.2.7'), data()), 'older-release')
        with self.assertRaisesRegex(RuntimeError, 'identity differs'):
            action(data(), data(digest='b' * 64))
        for invalid in (b'{}', b'{"message":"403"}', data().replace(b'RTXManager-', b'../RTXManager-')):
            with self.assertRaises(RuntimeError):
                action(None, invalid)

    def test_remote_download_resumes_and_restarts_if_range_is_ignored(self):
        function=mirror['verify_remote']
        class Response(io.BytesIO):
            url='https://gitee.com/file'
            def __init__(self,data,status=200,content_range='',interrupt=False):
                super().__init__(data);self.status=status;self.headers={'Content-Range':content_range};self.interrupt=interrupt
            def read(self,n=-1):
                if self.interrupt and self.tell():raise TimeoutError('interrupted')
                return super().read(n)
        with tempfile.TemporaryDirectory() as td:
            file=Path(td)/'test.exe';file.write_bytes(b'a'*262144+b'b'*262144)
            for status in (206,200):
                response=Response(b'b'*262144,206,'bytes 262144-524287/524288') if status==206 else Response(file.read_bytes())
                api=Mock(side_effect=[Response(b'a'*262144,interrupt=True),response])
                with patch('urllib.request.OpenerDirector.open',api),patch('time.sleep'):
                    function('https://gitee.com/file',file)
                self.assertEqual(api.call_args.args[0].get_header('Range'),'bytes=262144-')
            with patch('urllib.request.OpenerDirector.open',return_value=Response(b'z'*524288)):
                with self.assertRaises(RuntimeError):function('https://gitee.com/file',file)
            with patch('urllib.request.OpenerDirector.open',return_value=Response(b'b'*262144,206,'bytes 1-262144/524288')):
                with self.assertRaises(RuntimeError):function('https://gitee.com/file',file)

    def test_missing_release_null_or_404_creates_once_and_invalid_response_fails(self):
        function=mirror['ensure_release'];release={'name':'3.7.3','body':'Changes since 3.7.0'}
        for missing in (None,HTTPError('https://gitee.com',404,'missing',{},None)):
            api=Mock(side_effect=[missing,{'id':123}])
            with patch.dict(function.__globals__,api=api):
                self.assertEqual(function('v3.7.3',release,'a'*40),{'id':123})
            self.assertEqual(api.call_count,2)
            self.assertEqual(api.call_args.args[1]['body'],release['body'])
        api=Mock(return_value={'id':123})
        with patch.dict(function.__globals__,api=api):function('v3.7.3',release,'a'*40)
        self.assertEqual(api.call_count,1)
        for invalid in ([],{'id':'123'}):
            api=Mock(return_value=invalid)
            with patch.dict(function.__globals__,api=api):
                with self.assertRaises(RuntimeError):function('v3.7.3',release,'a'*40)
            self.assertEqual(api.call_count,1)

    def test_missing_local_upload_waits_and_duplicate_is_rejected(self):
        exe=Path('RTXManager-v3.7.0-x64.exe')
        self.assertFalse(mirror['verify_manual_exe']([],exe))
        asset={'name':exe.name,'browser_download_url':'https://gitee.com/example'}
        with self.assertRaises(RuntimeError):mirror['verify_manual_exe']([asset,asset],exe)
        function=mirror['verify_manual_exe']
        with patch.dict(function.__globals__,verify_remote=lambda url,path: None):
            self.assertTrue(function([asset],exe))
        with patch.dict(function.__globals__,verify_remote=lambda url,path: (_ for _ in ()).throw(RuntimeError('mismatch'))):
            with self.assertRaises(RuntimeError):function([asset],exe)

    def test_tag_sync_preserves_equivalent_annotated_and_lightweight_tags(self):
        commit='a'*40;annotation='b'*40;ref='refs/tags/v3.7.0'
        check=mirror['tag_push_required']
        self.assertTrue(check('', 'v3.7.0',commit))
        self.assertFalse(check(commit+'\t'+ref,'v3.7.0',commit))
        self.assertFalse(check(annotation+'\t'+ref+'\n'+commit+'\t'+ref+'^{}','v3.7.0',commit))
        with self.assertRaises(RuntimeError):check(annotation+'\t'+ref,'v3.7.0',commit)

    def assets(self,folder):
        exe=folder/'RTXManager-v3.7.0-x64.exe';exe.write_bytes(b'x'*1048576)
        (folder/'third-party-info.json').write_bytes(b'source fixture')
        manifest={'schema':1,'version':'3.7.0','file':exe.name,'bytes':exe.stat().st_size,'sha256':hashlib.sha256(exe.read_bytes()).hexdigest()}
        (folder/'update.json').write_text(json.dumps(manifest),'utf-8')
        files=[exe,folder/'update.json',folder/'third-party-info.json']
        (folder/'SHA256SUMS.txt').write_text(''.join(mirror['digest'](f)+'  '+f.name+'\n' for f in files),'utf-8')

    def test_manifest_uploaded_last(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder=Path(tmp);self.assets(folder)
            self.assertEqual(mirror['validate_assets'](folder,'v3.7.0')[-1].name,'update.json')

    def test_extra_source_or_changed_exe_is_rejected(self):
        for change in ('extra','exe','missing'):
            with self.subTest(change=change),tempfile.TemporaryDirectory() as tmp:
                folder=Path(tmp);self.assets(folder)
                if change=='extra':(folder/'private-main.py').write_text('not for publication')
                elif change=='exe':(folder/'RTXManager-v3.7.0-x64.exe').write_bytes(b'changed')
                else:(folder/'third-party-info.json').unlink()
                with self.assertRaises(RuntimeError):mirror['validate_assets'](folder,'v3.7.0')

    def test_checksum_path_injection_is_rejected(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder=Path(tmp);self.assets(folder)
            (folder/'SHA256SUMS.txt').write_text('a'*64+'  ../private-main.py\n')
            with self.assertRaises(RuntimeError):mirror['validate_assets'](folder,'v3.7.0')

    def test_actions_cannot_upload_an_exe_even_through_api_helper(self):
        with patch('urllib.request.OpenerDirector.open') as network:
            with self.assertRaisesRegex(RuntimeError, 'EXE upload'):
                mirror['api']('/releases/1/attach_files', {}, Path('RTXManager.exe'))
            network.assert_not_called()

    def test_small_assets_wait_for_exe_and_publish_update_last(self):
        function = mirror['mirror_small_assets']
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            self.assets(folder)
            files = mirror['validate_assets'](folder, 'v3.7.0')
            exe = folder / 'RTXManager-v3.7.0-x64.exe'
            attachments = [{'name': exe.name, 'url': 'https://gitee.com/example'}]
            events = []

            def api(path, fields=None, file=None):
                if file:
                    events.append(('upload', file.name))
                    attachments.append({'name': file.name, 'url': 'https://gitee.com/example'})
                return list(attachments)

            def verify(url, file):
                events.append(('verify', file.name))

            with patch.dict(function.__globals__, api=api, verify_remote=verify):
                self.assertFalse(function([], files, '/releases/1/attach_files', exe))
                self.assertEqual(events, [])
                self.assertTrue(function(attachments, list(reversed(files)), '/releases/1/attach_files', exe))
            self.assertEqual(events[0], ('verify', exe.name))
            self.assertEqual(events[-2:], [('upload', 'update.json'), ('verify', 'update.json')])
            self.assertNotIn(('upload', exe.name), events)

    def test_metadata_failure_withholds_update_and_never_overwrites(self):
        function = mirror['mirror_small_assets']
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            self.assets(folder)
            files = mirror['validate_assets'](folder, 'v3.7.0')
            exe = folder / 'RTXManager-v3.7.0-x64.exe'
            attachments = [{'name': p.name, 'url': 'https://gitee.com/example'} for p in files]
            api = Mock(return_value=attachments)

            def verify(url, file):
                if file.suffix != '.exe':
                    raise RuntimeError('mismatch')

            with patch.dict(function.__globals__, api=api, verify_remote=verify):
                with self.assertRaisesRegex(RuntimeError, 'mismatch'):
                    function(attachments, files, '/releases/1/attach_files', exe)
            self.assertTrue(all(len(call.args) == 1 for call in api.call_args_list))


class SourceMirrorTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix='rtxfg-mirror-test-')
        self.addCleanup(self.tmp.cleanup)
        self.base = Path(self.tmp.name)
        self.repo = self.base / 'source'
        self.remote = self.base / 'gitee.git'
        self.env = dict(os.environ, GIT_CONFIG_NOSYSTEM='1', GIT_CONFIG_GLOBAL=os.devnull,
                        GIT_AUTHOR_NAME='Offline test', GIT_AUTHOR_EMAIL='offline@example.invalid',
                        GIT_COMMITTER_NAME='Offline test', GIT_COMMITTER_EMAIL='offline@example.invalid')
        # Windows may assign the Administrators group as the temporary folder's
        # owner. Trust only repositories created by this test, in process-local
        # configuration; never change the user's global safe.directory list.
        test_repositories = (self.repo, self.remote, self.base / 'empty.git')
        self.env['GIT_CONFIG_COUNT'] = str(len(test_repositories))
        for index, repository in enumerate(test_repositories):
            self.env[f'GIT_CONFIG_KEY_{index}'] = 'safe.directory'
            self.env[f'GIT_CONFIG_VALUE_{index}'] = str(repository)
        self.git('init', '--initial-branch=main', str(self.repo))
        self.git('init', '--bare', '--initial-branch=main', str(self.remote))
        self.write('README.md', 'Public manager documentation\n')
        self.commit('Initial public documents')
        self.git('push', str(self.remote), 'main:main', cwd=self.repo)

    def git(self, *args, cwd=None):
        return subprocess.check_output(['git', '-c', 'commit.gpgsign=false', *args],
                                       cwd=cwd or self.base, env=self.env,
                                       stderr=subprocess.PIPE, text=True).strip()

    def write(self, relative, contents):
        path = self.repo / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(contents, encoding='utf-8')

    def commit(self, message):
        self.git('add', '--all', cwd=self.repo)
        self.git('commit', '-m', message, cwd=self.repo)
        return self.git('rev-parse', 'HEAD', cwd=self.repo)

    def sync(self):
        # Git uses an isolated local bare repository. No HTTP request is permitted.
        with patch('urllib.request.OpenerDirector.open', side_effect=AssertionError('offline test made an HTTP request')):
            return mirror['sync_main'](self.repo, self.env, str(self.remote))

    def remote_head(self):
        return self.git('--git-dir=' + str(self.remote), 'rev-parse', 'main')

    def test_source_sync_keeps_identical_history_and_is_idempotent(self):
        self.write('Cargo.toml', '[package]\nname="fixture"\n')
        self.write('rust/src/core.rs', '// public manager source\n')
        self.write('cloud/schemes.json', '{"maintainer":"public presets only"}\n')
        head = self.commit('Reviewed Rust source')
        self.assertEqual(self.sync(), 'fast-forwarded')
        self.assertEqual(self.remote_head(), head)
        self.assertEqual(self.sync(), 'already-current')

    def test_static_pointer_requires_exact_release_verified_bytes(self):
        original = self.remote_head()
        self.write('update.json', '{"candidate":"not yet signed"}\n')
        head = self.commit('Unverified update pointer')
        with self.assertRaisesRegex(RuntimeError, 'Static update manifest is unverified'):
            self.sync()
        self.assertEqual(self.remote_head(), original)
        with self.assertRaisesRegex(RuntimeError, 'Static update manifest is unverified'):
            mirror['sync_main'](self.repo, self.env, str(self.remote), verified_update=b'wrong bytes')
        expected = (self.repo / 'update.json').read_bytes()
        self.assertEqual(mirror['sync_main'](self.repo, self.env, str(self.remote), verified_update=expected), 'fast-forwarded')
        self.assertEqual(self.remote_head(), head)
        self.assertEqual(self.sync(), 'already-current')

    def test_private_file_in_intermediate_commit_is_rejected(self):
        original = self.remote_head()
        self.write('development/private.py', 'private research\n')
        self.commit('Accidental private input')
        (self.repo / 'development/private.py').unlink()
        self.write('README.md', 'Public documentation again\n')
        self.commit('Remove private input')
        with self.assertRaisesRegex(RuntimeError, 'allowlist'):
            self.sync()
        self.assertEqual(self.remote_head(), original)

    def test_source_mirror_cannot_add_replace_remove_or_revert_cloud_metadata(self):
        self.write('cloud/catalog.json', '{"revision":"verified"}\n')
        self.write('cloud/indexes/verified.json', '{"packages":[]}\n')
        self.commit('Previously verified cloud metadata')
        self.git('push', str(self.remote), 'main:main', cwd=self.repo)
        original = self.remote_head()
        mutations = [('cloud/catalog.json', '{"revision":"unverified"}\n'),
                     ('cloud/indexes/new.json', '{}\n'), ('cloud/indexes/verified.json', None)]
        for path, value in mutations:
            with self.subTest(path=path):
                self.git('reset', '--hard', original, cwd=self.repo)
                if value is None:
                    (self.repo / path).unlink()
                else:
                    self.write(path, value)
                self.commit('Unverified cloud edit')
                with self.assertRaisesRegex(RuntimeError, 'Cloud metadata differs'):
                    self.sync()
                self.assertEqual(self.remote_head(), original)
        self.git('reset', '--hard', original, cwd=self.repo)
        self.write('cloud/catalog.json', '{"revision":"unverified"}\n')
        self.commit('Unverified intermediate metadata')
        self.write('cloud/catalog.json', '{"revision":"verified"}\n')
        self.commit('Restore old metadata')
        with self.assertRaisesRegex(RuntimeError, 'history contains cloud'):
            self.sync()
        self.assertEqual(self.remote_head(), original)

    def test_stale_checkout_never_rolls_back_newer_remote(self):
        original = self.remote_head()
        self.write('README.md', 'Newer reviewed docs\n')
        head = self.commit('Newer docs')
        self.git('push', str(self.remote), 'main:main', cwd=self.repo)
        self.git('reset', '--hard', original, cwd=self.repo)
        self.assertEqual(self.sync(), 'gitee-ahead')
        self.assertEqual(self.remote_head(), head)
        self.write('README.md', 'Diverged docs\n')
        self.commit('Independent history')
        with self.assertRaisesRegex(RuntimeError, 'histories diverged'):
            self.sync()
        self.assertEqual(self.remote_head(), head)

    def test_first_sync_cannot_bootstrap_an_unverified_catalog(self):
        empty = self.base / 'empty.git'
        self.git('init', '--bare', '--initial-branch=main', str(empty))
        self.write('cloud/catalog.json', '{"revision":"unverified"}\n')
        self.commit('Unverified initial catalog')
        with self.assertRaisesRegex(RuntimeError, 'Cloud metadata differs'):
            mirror['sync_main'](self.repo, self.env, str(empty))
        self.assertEqual(self.git('--git-dir=' + str(empty), 'for-each-ref', '--format=%(refname)'), '')

    def test_feature_branch_from_before_a_verified_catalog_can_merge_without_rollback(self):
        self.git('checkout', '-b', 'feature', cwd=self.repo)
        self.write('rust/src/core.rs', '// independently reviewed feature\n')
        self.commit('Feature started before promotion')
        self.git('checkout', 'main', cwd=self.repo)
        self.write('cloud/catalog.json', '{"revision":"already-verified"}\n')
        self.commit('Cloud publication completed on both sites')
        self.git('push', str(self.remote), 'main:main', cwd=self.repo)
        self.git('merge', '--no-ff', 'feature', '-m', 'Merge reviewed source', cwd=self.repo)
        head = self.git('rev-parse', 'HEAD', cwd=self.repo)
        self.assertEqual(self.sync(), 'fast-forwarded')
        self.assertEqual(self.remote_head(), head)
        self.assertEqual(self.git('--git-dir=' + str(self.remote), 'show', 'main:cloud/catalog.json'),
                         '{"revision":"already-verified"}')

    def test_private_content_and_links_are_rejected_without_printing_secrets(self):
        check = mirror['validate_content']
        token = 'ghp_' + 'A' * 40
        with self.assertRaisesRegex(RuntimeError, 'GitHub credential') as error:
            check('rust/src/main.rs', token.encode())
        self.assertNotIn(token, str(error.exception))
        with self.assertRaisesRegex(RuntimeError, 'allowlist'):
            mirror['validate_tree'](self.repo, {'rust/src/main.rs': ('120000', 'blob', 'a' * 40)})
        for path in ['payloads/version.dll', 'log/game.txt', 'rust/native/probe.cpp',
                     'agent.md', '.env', 'tests/../development/private.rs', 'rust/src/../../private.rs']:
            self.assertFalse(mirror['allowed_source'](path), path)

    def test_workflows_share_cloud_publication_lock(self):
        for name in ('mirror-gitee.yml', 'payloads.yml'):
            text = (ROOT / '.github/workflows' / name).read_text(encoding='utf-8')
            self.assertIn('group: rtxfg-cloud-publish', text)
            self.assertIn('cancel-in-progress: false', text)
