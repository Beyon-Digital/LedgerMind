#!/usr/bin/env python3
"""Launch the pinned actual auth binary with a non-delivering synthetic OTP sink.

No service starts until this script is explicitly executed. Test DB credentials
are supplied through PYMONO_AUTH_TEST_DATABASE_URL, never command arguments.
OTP values remain in memory and are fetched only by the local test harness.
"""

import argparse
import json
import os
import re
import secrets
import signal
import subprocess
import tempfile
import threading
import urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

SYNTHETIC_PHONE = '+12025550123'  # NANP fictional 202-555-0123; never delivered.


def synthetic_email(value):
    value = value.strip().lower()
    if not re.fullmatch(r'[a-z0-9._+-]+@[a-z0-9.-]+\.invalid', value):
        raise ValueError('Only synthetic .invalid email is permitted')
    return value


def loopback_url(value, *, origin_only=False):
    url = urllib.parse.urlsplit(value)
    if (url.hostname not in ('127.0.0.1', 'localhost') or url.scheme != 'http'
            or url.username is not None or url.password is not None
            or url.query or url.fragment
            or (origin_only and url.path not in ('', '/'))):
        raise ValueError('Expected an explicit HTTP loopback test URL')
    return value.rstrip('/') if origin_only else value


def isolated_database(value):
    database = urllib.parse.urlsplit(value)
    if (database.scheme not in ('postgres', 'postgresql')
            or database.hostname != '127.0.0.1'
            or not re.fullmatch(r'/pymono_ledger_synthetic_[a-f0-9]{32}', database.path)
            or database.port in (None, 5432) or database.query or database.fragment):
        raise ValueError('Refusing a non-isolated test database target')
    return value


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', required=True)
    parser.add_argument('--port', type=int, required=True)
    parser.add_argument('--capture-port', type=int, required=True)
    parser.add_argument('--origin', required=True)
    parser.add_argument('--synthetic-email', required=True)
    parser.add_argument('--synthetic-phone', choices=[SYNTHETIC_PHONE],
                        help='Opt in to the exact reserved fictional SMS identifier')
    args = parser.parse_args()
    binary = Path(args.binary).resolve(strict=True)
    if binary.name != 'auth_service':
        raise SystemExit('Expected the built auth_service binary')
    email = synthetic_email(args.synthetic_email)
    origin = loopback_url(args.origin, origin_only=True)
    database_url = isolated_database(os.environ.get('PYMONO_AUTH_TEST_DATABASE_URL', ''))
    expected = {email: 'email_otp'}
    if args.synthetic_phone:
        expected[args.synthetic_phone] = 'sms'

    codes = {}
    state = {'delivered': 0, 'ready': False, 'failure': None}
    state_lock = threading.Lock()
    # No inherited AWS, proxy, auth, key-file, service, or user environment.
    with tempfile.TemporaryDirectory(prefix='pymono-auth-synthetic-') as run_dir:
        runtime_env = {
            'HOME': run_dir,
            'PATH': '/usr/bin:/bin',
            'APP_ENV': 'development',
            'AUTH_SERVICE_APP_ENV': 'development',
            'AUTH_SERVICE_PORT': str(args.port),
            'AUTH_SERVICE_DATABASE_URL': database_url,
            'AUTH_SERVICE_ISSUER_URL': f'http://127.0.0.1:{args.port}',
            'AUTH_SERVICE_MASTER_KEY': secrets.token_hex(32),
            'AUTH_SERVICE_JWT_PRIVATE_KEY_PATH': str(Path(run_dir) / 'absent-private.pem'),
            'AUTH_SERVICE_JWT_PUBLIC_KEY_PATH': str(Path(run_dir) / 'absent-public.pem'),
            'AUTH_SERVICE_LOG_JSON': 'true',
            'AUTH_SERVICE_CORS_ALLOWED_ORIGINS': origin,
            'AUTH_SERVICE_CORS_INCLUDE_DEFAULT_DEV_ORIGINS': 'false',
            'AUTH_SERVICE_ACCESS_TOKEN_EXPIRE_MINUTES': '1',
            'AUTH_SERVICE_ID_TOKEN_EXPIRE_MINUTES': '60',
            'AUTH_SERVICE_REFRESH_TOKEN_EXPIRE_DAYS': '1',
            'AUTH_SERVICE_USAGE_OUTBOX_ENABLED': 'false',
            'AUTH_SERVICE_RETENTION_SWEEPS_ENABLED': 'false',
            'AWS_EC2_METADATA_DISABLED': 'true',
            'RUST_LOG': 'info,sqlx=warn,sqlx::query=warn,sea_orm=warn',
        }
        class Capture(BaseHTTPRequestHandler):
            def log_message(self, *_):
                pass

            def do_GET(self):
                requested = urllib.parse.urlsplit(self.path)
                with state_lock:
                    if requested.path == '/__test__/state':
                        payload = dict(state)
                        status = 200
                    elif requested.path == '/__test__/otp':
                        query = urllib.parse.parse_qs(requested.query)
                        identifiers = query.get('email', []) + query.get('phone', [])
                        destination = identifiers[0] if len(identifiers) == 1 else None
                        code = codes.pop(destination, None) if destination in expected else None
                        payload, status = ({'otp': code}, 200) if code else ({'error': 'not_ready'}, 404)
                    else:
                        payload, status = {'error': 'not_found'}, 404
                body = json.dumps(payload).encode()
                self.send_response(status)
                self.send_header('Content-Type', 'application/json')
                self.send_header('Cache-Control', 'no-store')
                self.send_header('Content-Length', str(len(body)))
                self.end_headers()
                self.wfile.write(body)

        capture = ThreadingHTTPServer(('127.0.0.1', args.capture_port), Capture)
        try:
            child = subprocess.Popen(
                [str(binary)], cwd=run_dir, env=runtime_env,
                stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                text=True, bufsize=1,
            )
        except BaseException:
            capture.server_close()
            raise
        threading.Thread(target=capture.serve_forever, daemon=True).start()

        def logs():
            assert child.stdout is not None
            for raw in child.stdout:
                try:
                    entry = json.loads(raw)
                except json.JSONDecodeError:
                    # Never persist an unparsed potentially sensitive log line.
                    print(json.dumps({'event': 'auth_log_unparsed_redacted'}), flush=True)
                    continue
                fields = entry.get('fields', {})
                message = fields.get('message', '')
                if '[DEV OTP]' in message:
                    destination = str(fields.get('destination', '')).lower()
                    code = str(fields.get('code', ''))
                    with state_lock:
                        if (destination not in expected
                                or fields.get('channel') != expected[destination]
                                or not re.fullmatch(r'\d{6}', code)):
                            state['failure'] = 'unexpected_synthetic_delivery'
                            child.terminate()
                        else:
                            codes[destination] = code
                            state['delivered'] += 1
                    print(json.dumps({'event': 'synthetic_otp_captured_in_memory'}), flush=True)
                    continue
                if 'auth_service listening on' in message:
                    with state_lock:
                        state['ready'] = True
                # Preserve only an allowlisted event summary. No arbitrary
                # fields, URLs, credentials, claims, tokens, codes, or key data.
                print(json.dumps({
                    'event': 'auth_service_log',
                    'level': entry.get('level'),
                    'target': entry.get('target'),
                    'listening': 'auth_service listening on' in message,
                }), flush=True)

        log_thread = threading.Thread(target=logs, daemon=True)
        log_thread.start()

        def stop(_signum, _frame):
            if child.poll() is None:
                child.terminate()

        signal.signal(signal.SIGTERM, stop)
        signal.signal(signal.SIGINT, stop)
        try:
            returncode = child.wait()
            log_thread.join(timeout=5)
        finally:
            capture.shutdown()
            capture.server_close()
            if child.poll() is None:
                child.terminate()
                child.wait(timeout=10)
            with state_lock:
                codes.clear()
        return returncode


if __name__ == '__main__':
    raise SystemExit(main())
