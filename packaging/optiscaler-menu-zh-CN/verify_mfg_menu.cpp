// Link with the ImGui/FreeType objects of the matching build. Run outside any game.
#include <imgui/imgui.h>
#include <imgui/imgui_internal.h>
#ifdef TEST_MODERN
#include <imgui/imgui_modern_theme.h>
#endif
#include <menu/MfgMenuLanguage.h>
#include <menu/MenuZhFont.h>
#include <cstdio>
#include <fstream>
#include <string>

#define CHECK(test) do { if (!(test)) { std::fprintf(stderr, "FAIL %d: %s\n", __LINE__, #test); return 1; } } while (false)

int main()
{
    using namespace MfgMenuLanguage;
    const auto temp = std::filesystem::temp_directory_path() / (L"菜单-" + std::to_wstring(GetCurrentProcessId()));
    CHECK(std::filesystem::create_directory(temp));
    for (bool nested : {false, true})
    {
        auto base = nested ? temp / "MFG-Unlocker" : temp;
        if (nested)
            CHECK(std::filesystem::create_directory(base));
        auto file = base / "RTX40MFG-UI.ini";
        std::ofstream(file) << "[Overlay]\nLanguage=en\n[SceneFeed]\nStreamlinePath=MFGUnlock-Streamline\n";
        Init(temp, nested);
        CHECK(preferences == file && !MenuZh::enabled.load());
        CHECK(Select(true));
        Init(temp, nested);
        CHECK(MenuZh::enabled.load());
        wchar_t path[80]{};
        GetPrivateProfileStringW(L"SceneFeed", L"StreamlinePath", L"", path, 80, file.c_str());
        CHECK(wcscmp(path, L"MFGUnlock-Streamline") == 0);
        OnVisibility(true);
        CHECK(WritePrivateProfileStringW(L"Overlay", L"Language", L"en", file.c_str()));
        OnVisibility(true);
        CHECK(MenuZh::enabled.load());
        OnVisibility(false);
        OnVisibility(true);
        CHECK(!MenuZh::enabled.load());
        CHECK(Select(true));
        CHECK(SetFileAttributesW(file.c_str(), FILE_ATTRIBUTE_READONLY));
        CHECK(!Select(false) && saveFailed && MenuZh::enabled.load());
        CHECK(SetFileAttributesW(file.c_str(), FILE_ATTRIBUTE_NORMAL));
        CHECK(Select(false) && !saveFailed);
        CHECK(WritePrivateProfileStringW(L"Overlay", L"Language", L"unknown", file.c_str()));
        Init(temp, nested);
        CHECK(!MenuZh::enabled.load());
        CHECK(Select(true));
    }
    CHECK(MenuZh::Find("Menu language") == "菜单语言");
    CHECK(MenuZh::Find("Frame Gen") == "帧生成");
    CHECK(MenuZh::Find("MFG Unlocker") == "MFG 多帧生成");
    CHECK(MenuZh::Find("DLSSG Settings") == "DLSS 帧生成设置");
    CHECK(MenuZh::Find("Save Settings") == "保存设置");
    CHECK(MenuZh::Find("Applies immediately") == "立即生效");
    CHECK(MenuZh::Find("Needs a restart") == "需重启游戏");
    CHECK(MenuZh::Find("FG Overlap (experimental)") == "帧生成并行处理（实验性）");
    CHECK(MenuZh::Find("Can't switch: %s.", true) == "切换失败，%s。");
    CHECK(MenuZh::Find("%s active, but currently not used by the game\nPlease load into the game", true)
              .starts_with("%s 已加载"));
    CHECK(!MenuZh::Find("Save failed. Check write access to RTX40MFG-UI.ini.").empty());
    const char* unknown = "Unlisted label###id";
    const char* start = unknown;
    const char* end = nullptr;
    MenuZh::Visible(start, end, true);
    CHECK(start == unknown && end == nullptr);
    CHECK(std::string(MenuZh::Format("Unknown %.2f")) == "Unknown %.2f");
    for (size_t i=1; i<std::size(MenuZh::entries); ++i)
        CHECK(MenuZh::entries[i-1].english < MenuZh::entries[i].english);
    ImGui::CreateContext();
    auto& io = ImGui::GetIO();
    io.IniFilename = nullptr;
    io.BackendFlags |= ImGuiBackendFlags_RendererHasTextures;
    io.DisplaySize = {920, 640};
    io.DeltaTime = 1.0f / 60;
    auto* regular = io.Fonts->AddFontDefault();
    ImFontConfig cjk;
    cjk.MergeMode = true;
    cjk.FontDataOwnedByAtlas = false;
    io.Fonts->AddFontFromMemoryTTF(const_cast<unsigned char*>(kMenuFont), sizeof(kMenuFont), 16, &cjk, kMenuGlyphs);
    ImFont* faces[] = {regular,
#ifdef TEST_MODERN
        ModernTheme::EnsureFonts(),
#endif
    };
    for (auto* face : faces)
    {
        CHECK(face);
        ImGuiID id{};
        bool checked = false;
        ImVec2 pos{};
        for (int frame = 0; frame < 7; ++frame)
        {
            if (frame == 1 || frame == 3)
                CHECK(Select(frame == 3));
            if (frame == 4 || frame == 5)
            {
                io.AddMousePosEvent(pos.x, pos.y);
                io.AddMouseButtonEvent(0, frame == 4);
            }
            ImGui::NewFrame();
            if (!frame)
                for (auto range=kMenuGlyphs; *range; range+=2)
                    for (auto cp=range[0]; cp<=range[1]; ++cp)
                        CHECK(face->GetFontBaked(16)->FindGlyphNoFallback(cp));
            ImGui::SetNextWindowPos({0, 0});
            ImGui::SetNextWindowSize({680, 350});
            ImGui::Begin("MFG test");
            ImGui::PushFont(face, 16);
            ImGui::LogToBuffer();
            Draw();
            ImGui::Checkbox("Frame Generation##check", &checked);
            const auto newId = ImGui::GetItemID();
            CHECK(newId && (!id || id == newId));
            id = newId;
            pos = ImGui::GetItemRectMin();
            pos.x += 7;
            pos.y += 7;
            ImGui::Text("Latency: %.1f ms", 10.5);
            ImGui::TextUnformatted("Unknown setting");
            const std::string text = ImGui::GetCurrentContext()->LogBuffer.c_str();
            CHECK(text.contains("Unknown setting"));
            CHECK(text.contains(MenuZh::enabled.load() ? "帧生成" : "Frame Generation"));
            CHECK(text.contains(MenuZh::enabled.load() ? "菜单语言" : "Menu language"));
            CHECK(text.contains(MenuZh::enabled.load() ? "延迟：10.5 毫秒" : "Latency: 10.5 ms"));
            ImGui::LogFinish();
            ImGui::PopFont();
            ImGui::End();
            ImGui::Render();
            auto* atlas = io.Fonts->TexData;
            CHECK(atlas && atlas->Pixels && atlas->Width > 0 && atlas->Height > 0);
            atlas->SetTexID(1);
            atlas->SetStatus(ImTextureStatus_OK);
            CHECK(ImGui::GetDrawData()->TotalVtxCount > 0);
        }
        CHECK(checked);
    }
    ImGui::DestroyContext();
#ifdef TEST_MODERN
    ModernTheme::ForgetFonts();
#endif
    CHECK(std::filesystem::remove(temp / "MFG-Unlocker/RTX40MFG-UI.ini"));
    CHECK(std::filesystem::remove(temp / "MFG-Unlocker"));
    CHECK(std::filesystem::remove(temp / "RTX40MFG-UI.ini"));
    CHECK(std::filesystem::remove(temp));
    std::printf("PASS %zu fonts, %zu menu entries, language persistence, fallback and real ImGui frames\n",
        std::size(faces), std::size(MenuZh::entries));
}
