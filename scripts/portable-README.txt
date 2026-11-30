Media Organizer — 휴대용(포터블) 버전 / portable version
==========================================================

실행 / Run
  "Media Organizer.exe" 를 더블클릭하세요. 설치가 필요 없습니다.
  Double-click "Media Organizer.exe". No installation needed.

  이 폴더 안의 파일을 함께 두세요 (ffmpeg.exe, ffprobe.exe, ai\ 폴더).
  Keep the files in this folder together (ffmpeg.exe, ffprobe.exe, the ai\ folder).

  Windows 10/11 에 기본 포함된 WebView2 가 필요합니다. 없으면 Microsoft 에서 설치하세요.
  Needs WebView2, which Windows 10/11 include. If missing, install it from Microsoft.

업데이트 / Updates
  자동 업데이트는 설치판에서만 동작합니다. 새 버전은 이 폴더를 새 zip 으로 덮어쓰세요.
  사진 목록과 설정은 %APPDATA%\com.mediaorganizer.app 에 있어 덮어써도 유지됩니다.
  Auto-update works only for the installed version. To update, replace this folder with the new
  zip. Your library index and settings live in %APPDATA%\com.mediaorganizer.app and are kept.

vas\ — 이미지 분류 도구 / image classification toolkit
  vas\vas.exe                         명령줄 도구 (네트워크·AI 사용 없음) / command-line tool, no network, no AI
  vas\.claude\skills\               Claude Code 스킬 (classify-images, vas-p0) / the Claude Code Skills
  vas\taxonomy\                       분류 프로필 / classification profiles
  vas\README.md                       사용법과 P0 절차 / how to use it, and the P0 steps

  P0 테스트 / P0 test:
    Claude 앱에서 Claude Code 를 "vas" 폴더로 열고 입력하세요 / Open Claude Code on the "vas"
    folder in the Claude app and type:   /vas-p0 "C:\path\to\your\images"
    나머지는 Claude 가 처리하고, 검토 화면을 열어 드립니다. / Claude does the rest and opens a
    review page for you.

  Media Organizer 자체는 오프라인으로 동작하며 이 도구를 호출하지 않습니다.
  Media Organizer itself stays offline and does not call this toolkit.

오픈소스 라이선스 / Open-source licences: THIRD_PARTY_NOTICES.md, FFMPEG-LICENSE.txt, ai\*-LICENSE.txt
