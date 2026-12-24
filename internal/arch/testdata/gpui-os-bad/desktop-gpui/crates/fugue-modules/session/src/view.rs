cx.prompt_for_paths(options);
cx.open_with_system(path);
App::reveal_path(cx, path);
// cx.reveal_path(path) in a comment is fine
ui_kit::reveal(&path, cx);
