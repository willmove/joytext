import json
import subprocess
import sys
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile


def main():
    root = Path(__file__).resolve().parent.parent
    metadata = subprocess.check_output(
        ["cargo", "metadata", "--locked", "--format-version", "1"], cwd=root
    )
    dependencies = sorted(
        (package for package in json.loads(metadata)["packages"] if package["source"]),
        key=lambda package: (package["name"], package["version"]),
    )

    index = ["JoyText Rust dependencies", ""]
    with ZipFile(sys.argv[1], "w", ZIP_DEFLATED, strict_timestamps=False) as archive:
        archive.write(root / "packaging/THIRD-PARTY-NOTICES.md", "SYNTAX-NOTICES.md")
        for package in dependencies:
            crate = f"{package['name']}-{package['version']}"
            location = Path(package["manifest_path"]).parent
            license_file = package["license_file"]
            license_expression = package["license"] or license_file or "See crate metadata"
            index.append(f"{crate}: {license_expression}")
            documents = {
                file
                for file in location.rglob("*")
                if file.name.upper().startswith(
                    ("LICENSE", "COPYING", "NOTICE", "UNLICENSE", "COPYRIGHT")
                )
                and file.is_file()
            }
            if license_file:
                file = (location / license_file).resolve()
                if file.is_relative_to(location) and file.is_file():
                    documents.add(file)
            for document in sorted(documents):
                name = document.relative_to(location).as_posix()
                archive.write(document, f"{crate}/{name}")
        archive.writestr("THIRD-PARTY-NOTICES.txt", "\n".join(index) + "\n")


if __name__ == "__main__":
    main()
