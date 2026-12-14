#!/usr/bin/env python3
"""Fiction-only checks for shared MCP/iOS draft-link configuration."""
import gzip
import json
import runpy
import tempfile
import unittest
from email.message import Message
from io import BytesIO
from pathlib import Path
from unittest.mock import patch

MODULE = runpy.run_path(str(Path(__file__).with_name('configure-draft-links.py')))


class DraftLinkConfiguration(unittest.TestCase):
    def test_one_origin_configures_both_clients(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            MODULE['configure']('https://links.example.com/', root / 'data', root / 'ios')
            self.assertEqual(json.loads((root / 'data/draft-links.json').read_text()),
                             {'base_url': 'https://links.example.com'})
            self.assertEqual((root / 'ios/Config/Links.xcconfig').read_text(),
                             'CXMAIL_LINK_HOST = links.example.com\n')

    def test_refuses_credentials_ports_paths_and_transport_changes(self):
        for origin in ['http://links.example.com', 'https://user:secret@links.example.com',
                       'https://links.example.com:443', 'https://links.example.com/path',
                       'https://links.example.com?token=bad', 'https://links.example.com#send',
                       'https://links..example.com', 'https://localhost']:
            with self.subTest(origin=origin), self.assertRaises(ValueError):
                MODULE['link_host'](origin)


class AssociationVerification(unittest.TestCase):
    def test_each_delivery_variant_must_cover_both_paths(self):
        verify = runpy.run_path(str(Path(__file__).with_name('verify-draft-links.py')))['verify']
        identifier = 'ABCDEFGHIJ.app.cxmail.remote'
        stale = None

        def serve(request, timeout):
            compressed = request.get_header('Accept-encoding') == 'gzip'
            paths = [{'/': '/draft/*'}, {'/': '/campaigns/*'}]
            if request.host.startswith('app-site-association.') and compressed == stale:
                paths.pop()
            data = json.dumps({'applinks': {'details': [{'appIDs': [identifier], 'components': paths}]}}).encode()
            stream = BytesIO(gzip.compress(data) if compressed else data)
            stream.url = request.full_url
            stream.headers = Message()
            stream.headers['Content-Type'] = 'application/json'
            if compressed:
                stream.headers['Content-Encoding'] = 'gzip'
            return stream

        with patch('urllib.request.urlopen', side_effect=serve) as request, patch('builtins.print'):
            verify('https://links.example.com', identifier)
            self.assertEqual(request.call_count, 4)
            for stale in (False, True):
                with self.assertRaisesRegex(SystemExit, 'Apple CDN'):
                    verify('https://links.example.com', identifier)


if __name__ == '__main__':
    unittest.main()
