"""Runs `plughost check --json` on a bundle and prints its report, failing on a warning as on a failure: a warning on
plugframe's own bundles, as output that goes on after the tail the plugin reports, is a defect.

Usage: plughost_check.py <plughost> [check options] <bundle>
"""

import json
import subprocess
import sys


def main() -> int:
    plughost, *arguments = sys.argv[1:]
    checked = subprocess.run([plughost, "check", "--json", *arguments], capture_output=True, encoding="utf-8")
    sys.stderr.write(checked.stderr)
    try:
        report = json.loads(checked.stdout)
    except json.JSONDecodeError:
        sys.stdout.write(checked.stdout)
        return checked.returncode or 1
    print(report["target"])
    items = [report["scan"]]
    for plugin in report["classes"]:
        print(f"{plugin['name']} | {plugin['format']} {plugin['version']} | {plugin['id']}")
        items.extend(plugin["items"])
    stopped = False
    for item in items:
        print(f"  {item['name']:<20} {item['status']:<8} {item['detail']}")
        stopped |= item["status"] in ("failed", "warning")
    passed = checked.returncode == 0 and report["passed"] and not stopped
    print(f"result: {'passed' if passed else 'failed'}")
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
