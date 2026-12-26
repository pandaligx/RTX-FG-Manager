#pragma once

#ifndef MFG_MENU_RUNTIME_LANGUAGE
#error Enable MFG_MENU_RUNTIME_LANGUAGE for every localized host translation unit
#endif

#include <windows.h>
#include <filesystem>
#include <imgui/imgui.h>
#include "MenuZh.h"

// Share the documented MFG preference. Reload on opening Insert, never on each frame.
namespace MfgMenuLanguage
{
inline std::filesystem::path preferences;
inline bool wasOpen = false;
inline bool saveFailed = false;

inline void Reload()
{
    wchar_t code[32]{};
    GetPrivateProfileStringW(L"Overlay", L"Language", L"", code, ARRAYSIZE(code), preferences.c_str());
    const bool regionDefault = !code[0] || _wcsicmp(code, L"auto") == 0;
    const bool chinese = _wcsicmp(code, L"zh-CN") == 0 ||
                         (regionDefault && GetUserGeoID(GEOCLASS_NATION) == 45);
    MenuZh::enabled.store(chinese, std::memory_order_relaxed);
}

inline void Init(const std::filesystem::path& game, bool nested)
{
    preferences = (nested ? game / L"MFG-Unlocker" : game) / L"RTX40MFG-UI.ini";
    wasOpen = false;
    saveFailed = false;
    Reload();
}

inline void OnVisibility(bool open)
{
    if (open && !wasOpen)
        Reload();
    wasOpen = open;
}

inline bool Select(bool chinese)
{
    saveFailed = preferences.empty() ||
                 !WritePrivateProfileStringW(L"Overlay", L"Language", chinese ? L"zh-CN" : L"en", preferences.c_str());
    if (!saveFailed)
        MenuZh::enabled.store(chinese, std::memory_order_relaxed);
    return !saveFailed;
}

inline void Draw()
{
    const char* const names[] = { "English", "简体中文" };
    int choice = MenuZh::enabled.load(std::memory_order_relaxed) ? 1 : 0;
    ImGui::SetNextItemWidth(ImGui::GetFontSize() * 9.0f);
    if (ImGui::Combo("Menu language###rtxmfg_language", &choice, names, 2))
        Select(choice == 1);
    ImGui::SetItemTooltip("%s", "Saved immediately. Reopen the MFG overlay or restart the game to refresh it.");
    if (saveFailed)
        ImGui::TextWrapped("%s", "Save failed. Check write access to RTX40MFG-UI.ini.");
}
}
