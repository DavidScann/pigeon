"""Drive the app's inbox and message retry methods with a disposable Swift bridge."""
import os
from pathlib import Path
import subprocess
import tempfile

ios = Path(__file__).resolve().parent.parent
model = (ios / 'Pigeon/Model.swift').read_text()
read = model[model.index('    private func readChats('):model.index('    func moreChats(')]
pages = model[model.index('    func rows('):model.index('    func viewed(')]
# Run the real production code with an in-memory replacement for the asynchronous C boundary.
with tempfile.TemporaryDirectory(prefix='pigeon-inbox-') as folder:
    work = Path(folder)
    source = (ios / 'HostTests/InboxReadTests.swift').read_text()
    production = work / 'InboxRead.swift'
    production.write_text(source.replace('// Production methods', read + pages))
    engine = (ios / 'Pigeon/Engine.swift').read_text()
    (work / 'Types.swift').write_text('import Foundation\n' + engine[engine.index('typealias Row ='):])
    subprocess.run([os.environ.get('SWIFTC', 'swiftc'), '-swift-version', '5', '-warnings-as-errors',
                    '-module-cache-path', str(work / 'cache'), str(work / 'Types.swift'),
                    str(production), '-o', str(work / 'inbox')], check=True, timeout=90)
    subprocess.run([str(work / 'inbox')], check=True, timeout=30)
