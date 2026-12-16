import copy
import importlib.util
import json
import subprocess
import tempfile
import unittest
from unittest import mock
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location('names', ROOT / 'tools/build_game_names.py')
names = importlib.util.module_from_spec(spec)
spec.loader.exec_module(names)


class CatalogTests(unittest.TestCase):
    def setUp(self):
        self.catalog = json.loads((ROOT / 'rust/assets/game-names.json').read_text(encoding='utf-8'))

    def test_bundled_matches_immutable_manifest(self):
        manifest = json.loads((ROOT / 'cloud/game-names.json').read_text())
        data = (ROOT / 'cloud/names' / manifest['file']).read_bytes()
        self.assertEqual(data, (ROOT / 'rust/assets/game-names.json').read_bytes())
        self.assertEqual(names.hashlib.sha256(data).hexdigest(), manifest['sha256'])
        self.assertEqual(len(data), manifest['bytes'])
        directory = json.loads((ROOT / 'recommendations/src/game-directory.json').read_text(encoding='utf-8'))
        self.assertEqual(directory['entries'], self.catalog['entries'])
        names.validate(self.catalog)

    def test_display_feed_matches_both_bundled_parts_without_changing_store_data(self):
        feed = json.loads((ROOT / 'cloud/game-names-v3.json').read_bytes())
        self.assertEqual(feed['schema'], 3)
        self.assertEqual(feed['games'], json.loads((ROOT / 'cloud/game-names.json').read_bytes()))
        part = feed['labels']
        data = (ROOT / 'cloud/names' / part['file']).read_bytes()
        self.assertEqual(data, (ROOT / 'rust/assets/game-labels.json').read_bytes())
        self.assertEqual(len(data), part['bytes'])
        self.assertEqual(names.hashlib.sha256(data).hexdigest(), part['sha256'])
        labels = json.loads(data)
        self.assertEqual(labels['revision'], part['revision'])
        ids = {e['id'] for e in labels['entries']}
        self.assertEqual(len(ids), len(labels['entries']))
        self.assertTrue(ids.isdisjoint(e['id'] for e in self.catalog['entries']))
        for row in labels['entries']:
            self.assertEqual(set(row), {'id', 'zh', 'en'})
            self.assertTrue(names.valid_text(row['en']) and names.valid_text(row['zh']))
        self.assertGreater(len(self.catalog['entries']) + len(ids), 7000)

    def test_new_windows_titles_update_without_store_ids_and_survive_incomplete_queries(self):
        def row(num, lang='zh', zh='新游戏'):
            return {'item': {'value': f'http://www.wikidata.org/entity/Q{num}'},
                    'en': {'value': f'Example {num}'}, 'zh': {'value': zh, 'xml:lang': lang}}
        rows = [row(i) for i in range(1, 10)] + [
            row(2, 'zh-hans', '新游戏二'), row(2, 'zh-cn', '新游戏 2'),
            row(30, zh='bad name'), row(31, zh='字' * 161), row(32, zh='错误\u202e'),
        ]
        with tempfile.TemporaryDirectory(prefix='rtxfg-names-feed-') as folder:
            root = Path(folder)
            (root / 'cloud/names').mkdir(parents=True)
            (root / 'rust/assets').mkdir(parents=True)
            games = root / 'rust/assets/game-names.json'
            games.write_text('{"entries":[{"id":"Q1"}]}')
            legacy = root / 'cloud/game-names.json'
            legacy.write_text('{"revision":101}')
            feed = root / 'cloud/game-names-v3.json'
            names.publish_labels(root, rows, 100)
            initial = feed.read_bytes()
            labels = root / 'rust/assets/game-labels.json'
            original = labels.read_bytes()
            entries = json.loads(original)['entries']
            self.assertEqual(len(entries), 8)
            self.assertEqual(entries[0], {'id': 'Q2', 'en': 'Example 2', 'zh': '新游戏 2'})
            names.publish_labels(root, list(reversed(rows)), 102)
            self.assertEqual(feed.read_bytes(), initial)
            for broken in [[], rows[:3]]:
                with self.assertRaises(ValueError):
                    names.publish_labels(root, broken, 103)
                self.assertEqual(labels.read_bytes(), original)
                self.assertEqual(feed.read_bytes(), initial)
            # Gaining a store mapping removes the redundant title. The legacy
            # client manifest and the previous immutable blob remain untouched.
            games.write_text('{"entries":[{"id":"Q1"},{"id":"Q2"}]}')
            names.publish_labels(root, rows, 104)
            self.assertEqual(json.loads(labels.read_bytes())['entries'], entries[1:])
            self.assertEqual(json.loads(feed.read_bytes())['labels']['revision'], 104)
            self.assertEqual(legacy.read_text(), '{"revision":101}')
            self.assertEqual((root / 'cloud/names' / json.loads(initial)['labels']['file']).read_bytes(), original)

    def test_catalog_bytes_survive_windows_git_checkout(self):
        # Git for Windows commonly has autocrlf=true. Integrity metadata must
        # describe the checked-out bytes as well as the repository blobs.
        with tempfile.TemporaryDirectory(prefix='rtxfg-names-eol-') as folder:
            root = Path(folder)
            def git(*args):
                subprocess.run(['git', *args], cwd=root, check=True, capture_output=True)
            git('init', '--quiet')
            git('config', 'core.autocrlf', 'true')
            (root / '.gitattributes').write_bytes((ROOT / '.gitattributes').read_bytes())
            paths = ['cloud/names/names-' + 'a' * 20 + '.json', 'rust/assets/game-names.json',
                     'rust/assets/game-labels.json']
            data = b'{"entries":[]}\n'
            for name in paths:
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(data)
            git('add', '--', '.gitattributes', *paths)
            for name in paths:
                (root / name).unlink()
            git('checkout-index', '--all', '--force')
            for name in paths:
                self.assertEqual((root / name).read_bytes(), data, name)

    def test_truncated_source_and_mass_renames_are_rejected(self):
        next_catalog = copy.deepcopy(self.catalog)
        next_catalog['entries'] = next_catalog['entries'][:100]
        with self.assertRaises(ValueError): names.guard(self.catalog, next_catalog)
        next_catalog = copy.deepcopy(self.catalog)
        for game in next_catalog['entries'][:200]: game['zh'] = '错误名称'
        with self.assertRaises(ValueError): names.guard(self.catalog, next_catalog)

    def test_curated_corrections_survive_refresh(self):
        overrides = json.loads((ROOT / 'tools/game-name-overrides.json').read_text(encoding='utf-8'))
        next_catalog = copy.deepcopy(self.catalog)
        for game in next_catalog['entries']:
            if game['id'] == 'Q112307228': game['zh'] = '風暴之門'
        names.customize(next_catalog, overrides)
        self.assertEqual(next_catalog['entries'], self.catalog['entries'])
        names.guard(self.catalog, next_catalog)

    def test_paths_exe_only_and_conflicting_ids_rejected(self):
        for field, value in [('files', ['../other']), ('executables', ['../Game.exe'])]:
            catalog = copy.deepcopy(self.catalog)
            catalog['rules'][0][field] = value
            with self.assertRaises(ValueError): names.validate(catalog)
        catalog = copy.deepcopy(self.catalog)
        catalog['rules'][0].pop('files')
        with self.assertRaises(ValueError): names.validate(catalog)
        catalog = copy.deepcopy(self.catalog)
        catalog['entries'][1]['keys'].append(catalog['entries'][0]['keys'][0])
        with self.assertRaises(ValueError): names.validate(catalog)

    def test_automation_has_explicit_mirror_and_only_name_paths(self):
        workflow = (ROOT / '.github/workflows/update-game-names.yml').read_text()
        self.assertIn('python tools/gitcode_ci.py', workflow)
        self.assertIn('RELEASE_TAG: \'\'', workflow)
        self.assertIn('git add -- rust/assets/game-names.json cloud/game-names.json cloud/names', workflow)
        self.assertIn('cloud/names recommendations/src/game-directory.json', workflow)
        self.assertIn('rust/assets/game-labels.json cloud/game-names-v3.json', workflow)
        self.assertIn('--windows-labels --fetch', workflow)
        self.assertLess(workflow.index('node recommendations/src/build-games.mjs'), workflow.index('git add --'))
        self.assertIn('node --test recommendations/tests/games.test.mjs', workflow)
        self.assertNotIn('--force', workflow)

    def test_fetch_combines_all_platforms_and_gog_qualifiers(self):
        batches = [[{'batch': i}] for i in range(6)]
        with mock.patch.object(names, 'fetch_rows', side_effect=batches) as fetch:
            rows = json.loads(names.fetch())['results']['bindings']
        self.assertEqual(rows, [row for batch in batches for row in batch])
        self.assertEqual(fetch.call_count, 6)
        for prop, call in zip(names.PROPERTIES, fetch.call_args_list):
            self.assertIn(f'?item wdt:{prop} ?id.', call.args[0])
        self.assertIn('?statement pq:P12727 ?id.', fetch.call_args_list[-1].args[0])

    def test_incomplete_platform_refresh_never_returns_partial_catalog(self):
        with mock.patch.object(names, 'fetch_rows', side_effect=[[{'item': 'saved'}], TimeoutError('upstream')]):
            with self.assertRaises(TimeoutError):
                names.fetch()
        with mock.patch.object(names, 'fetch_rows', return_value=[]):
            with self.assertRaisesRegex(ValueError, 'Empty source'):
                names.fetch()

    def test_game_catalog_accepts_only_same_origin_tls_redirects(self):
        src='https://query.wikidata.org/sparql'
        req=names.urllib.request.Request(src)
        follow=names.QueryRedirect().redirect_request
        self.assertEqual(follow(req,None,302,'',{},src+'/').full_url,src+'/')
        for url in ['http://query.wikidata.org/', 'https://example.org/', 'https://query.wikidata.org:8080/']:
            with self.assertRaisesRegex(RuntimeError, 'Unexpected game catalog redirect'):
                follow(req,None,302,'',{},url)

    def test_truncated_json_is_retried_without_relaxed_parsing(self):
        bad = mock.MagicMock()
        bad.__enter__.return_value.read.return_value = b'{"results":{"bindings":["bad\nvalue"]}}'
        good = mock.MagicMock()
        good.__enter__.return_value.read.return_value = b'{"results":{"bindings":[]}}'
        with mock.patch.object(names.urllib.request.OpenerDirector, 'open', side_effect=[bad, good]) as request, mock.patch.object(names.time, 'sleep'):
            self.assertEqual(names.fetch_rows(names.QUERIES[0], names.time.monotonic() + 240), [])
        self.assertEqual(request.call_count, 2)


if __name__ == '__main__': unittest.main()
