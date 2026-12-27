"""Localize the matching dashdogy/OptiScaler source, preserving the original renderer."""
import argparse
from pathlib import Path
import re
import shutil
import subprocess

ROOT = Path(__file__).resolve().parent
VERSIONS = {
    "1.7.3": ("mfgunlocker-v1.7.2", "7f382da9c5f59b85539f1556afc1b88c3fe07330"),
    "1.8.0": ("mfgunlocker-v1.8.0", "9267fa83af40f495892377677ed19f7dd9419c8e"),
    "1.8.1": ("mfgunlocker-v1.8.1", "50dc2b121cf48e13248448743b74c7e490fac43b"),
    "1.8.2": ("mfgunlocker-v1.8.2", "68c3df81ffedb8540bbc702591ffe7f487fa8af0"),
}


def translate_live_switches(text):
    # 1.8.2 builds tooltips from several parts after selecting the current API.
    # Translate at composition time and leave the option values and IDs alone.
    def replace(old, new, count=1):
        nonlocal text
        if text.count(old) != count:
            raise ValueError(f"Unrecognized 1.8.2 live switching UI at {old}")
        text = text.replace(old, new)

    replace('option.tooltip += option.tooltip.empty() ? "" : "\\n\\n";',
            'if (auto display = MenuZh::Find(option.tooltip); !display.empty())\n'
            '                option.tooltip = display;\n'
            '            option.tooltip += option.tooltip.empty() ? "" : "\\n\\n";', 2)
    replace('? "Applies immediately" : "Needs a restart"',
            '? MenuZh::Format("Applies immediately") : MenuZh::Format("Needs a restart")', 2)
    tip = r'''"\nTurn the game's FSR FG off and on again after picking it"'''
    replace('option.tooltip += ' + tip + ';', 'option.tooltip += MenuZh::Format(' + tip + ');')
    replace(r'''return std::string(tip) + "\n\nApplies immediately\n"
                                  "The max frame multiplier the game offers can stay limited\n"
                                  "to what was available at startup until a restart";''',
            r'''return std::string(MenuZh::Format(tip)) + "\n\n" + MenuZh::Format("Applies immediately") +
               "\n" + MenuZh::Format("The max frame multiplier the game offers can stay limited\n"
                                      "to what was available at startup until a restart");''')
    replace(r'''notification.setContent("Can't switch to %s, %s.\nStaying on %s.", optionLabel(selected).c_str(), reason,''',
            r'''notification.setContent(MenuZh::Format("Can't switch to %s, %s.\nStaying on %s."), optionLabel(selected).c_str(), MenuZh::Format(reason),''')
    replace('''notification.setContent("Can't switch: %s.", rollbackReason.c_str());''',
            '''notification.setContent(MenuZh::Format("Can't switch: %s."), MenuZh::Format(rollbackReason.c_str()));''')
    return text


def finalize(folder, version):
    base = folder / "OptiScaler"
    source = base / "menu/menu_common.cpp"
    text = source.read_text(encoding="utf-8")
    # Put the selector in both the ASI tab and the regular Menu tab. Labels
    # passed to the plugin API stay in English to preserve selection and IDs.
    text, count = re.subn(
        r'^(\s*)PluginApi::DrawTab\(selectedMenuTab - builtinTabCount,',
        r'\1if (pluginTabs[selectedMenuTab - builtinTabCount].name == "MFG Unlocker")'
        r'\n\1    MfgMenuLanguage::Draw();\n\1PluginApi::DrawTab(selectedMenuTab - builtinTabCount,',
        text, flags=re.M,
    )
    if count != 1:
        raise ValueError("Unrecognized plugin tab layout")
    if version == "1.8.2":
        text = translate_live_switches(text)
    source.write_text(text, encoding="utf-8", newline="\n")

    # The newer alternative theme draws titles directly and uses its own fonts.
    if version != "1.7.3":
        theme = base / "include/imgui/imgui_modern_theme.cpp"
        text = theme.read_text(encoding="utf-8")
        for before, after in (
            ('#include "imgui_modern_font.h"', '''#include "imgui_modern_font.h"
#include "../../menu/MenuZh.h"
#include "../../menu/MenuZhFont.h"

static const char* DisplayLabel(const char* s)
{
    if (!s)
        return s;
    const char* end = nullptr;
    MenuZh::Visible(s, end, true);
    return s;
}'''),
            ('    auto font = atlas->AddFont(&config);', '''    auto font = atlas->AddFont(&config);
    ImFontConfig cjk;
    cjk.MergeMode = true;
    cjk.DstFont = font;
    cjk.FontDataOwnedByAtlas = false;
    atlas->AddFontFromMemoryTTF(const_cast<unsigned char*>(kMenuFont), sizeof(kMenuFont),
                                config.SizePixels, &cjk, kMenuGlyphs);'''),
            ('    window->DrawList->AddText(s_boldFont,', '    name = DisplayLabel(name);\n    window->DrawList->AddText(s_boldFont,'),
            ('        const ImVec4 clip(x1, y1, x2 - 2.0f * u, y2);', '''        const char* caption = DisplayLabel(tabs[i].label);
        const ImVec4 clip(x1, y1, x2 - 2.0f * u, y2);'''),
            ('GetColor(Color::Text), tabs[i].label,', 'GetColor(Color::Text), caption,'),
            ('ImGui::FindRenderedTextEnd(tabs[i].label), 0.0f, &clip);', 'ImGui::FindRenderedTextEnd(caption), 0.0f, &clip);'),
            ('GetColor(Color::Text), label, nullptr, 0.0f, &clip);', 'GetColor(Color::Text), DisplayLabel(label), nullptr, 0.0f, &clip);'),
            ('ImGui::GetColorU32(textColor), text, nullptr, 0.0f, &clip);', 'ImGui::GetColorU32(textColor), DisplayLabel(text), nullptr, 0.0f, &clip);'),
            ('Color::Shadow : Color::Text), text, nullptr, 0.0f, &clip);', 'Color::Shadow : Color::Text), DisplayLabel(text), nullptr, 0.0f, &clip);'),
        ):
            if text.count(before) != 1:
                raise ValueError(f"Unrecognized modern theme layout at {before}")
            text = text.replace(before, after)
        theme.write_text(text, encoding="utf-8", newline="\n")
    # Two upstream comments use Windows-1252. Use one source encoding for /utf-8.
    for header in ("shaders/output_scaling/OS_Common.h", "hooks/Advapi32_Hooks.h"):
        path = base / header
        try:
            path.read_bytes().decode("utf-8")
        except UnicodeDecodeError:
            path.write_bytes(path.read_bytes().decode("cp1252").encode("utf-8"))
    path = base / "dllmain.cpp"
    raw = path.read_bytes()
    for buf in (b"deviceName", b"instanceName"):
        if b"wchar_t " + buf + b"[256]" in raw:
            size = b"std::size(" + buf + b")"
            raw = raw.replace(b"DWORD " + buf + b"Length = " + size + b";",
                              b"DWORD " + buf + b"Length = static_cast<DWORD>(" + size + b");")
    path.write_bytes(raw)


def prepare(folder, version):
    ui = folder / "OptiScaler/menu"
    source = ui / "menu_common.cpp"
    patch = ROOT / "mfg-1.7.3-host.patch"
    # 1.8.x adds an include after imgui_internal.h. Keep the two adjacent lines
    # of context and check all hunks before changing any source.
    apply = ["git", "apply", "--ignore-space-change", "-C2"]
    subprocess.run([*apply, "--check", patch], cwd=folder, check=True)
    subprocess.run([*apply, patch], cwd=folder, check=True)
    text = source.read_text(encoding="utf-8")
    begin = text.index("    wchar_t language[32] = {};")
    end = text.index("\n", text.index("    MenuZh::enabled.store(", begin))
    nested = "false" if version == "1.7.3" else "true"
    text = text[:begin] + f"    MfgMenuLanguage::Init(Util::DllPath().parent_path(), {nested});" + text[end:]
    for anchor, replacement in (
        ('#include "MenuZh.h"', '#include "MfgMenuLanguage.h"'),
        ('    SectionTitle("Menu");', '    SectionTitle("Menu");\n    MfgMenuLanguage::Draw();'),
        ('    HandleMenuShortcuts(ctx);', '    HandleMenuShortcuts(ctx);\n    MfgMenuLanguage::OnVisibility(_isVisible);'),
    ):
        if text.count(anchor) != 1:
            raise ValueError(f"Unexpected {version} menu source at {anchor}")
        text = text.replace(anchor, replacement)
    source.write_text(text, encoding="utf-8", newline="\n")
    for name in ("MenuZh.h", "MfgMenuLanguage.h"):
        shutil.copyfile(ROOT / name, ui / name)
    finalize(folder, version)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("version", choices=VERSIONS, help="MFG Unlocker version")
    args = parser.parse_args()
    prepare(args.folder.resolve(), args.version)
