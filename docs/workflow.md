# 项目化工作流

TexMCP 不是"一次调用出一张图"的工具箱，而是一个有状态的材质项目工作台。所有操作都挂在项目上，产物、候选、血缘、导出都留在项目目录里，可追溯、可回退。

## 目录布局

```
<project_root>/<project_id>/
├── project.json        项目清单（唯一真相源）
├── candidates/         生成与迭代的候选，按时间戳命名，永不覆盖
├── active/             被 accept 的主资产
├── derived/            通道派生结果（normal / roughness / …）
└── export/             最终二进制交付（EXR / DDS / KTX2）
```

候选**只增不改**。想回退就重新 `accept_candidate` 一个旧候选，不需要"撤销"概念。

## 标准流程

1. **建项目** `project_create`
   定下引擎目标、分辨率、需要的通道集合。这一步就把参数锁死，后面所有产物按同一规格产出，不会出现 1024 的 base color 配 2048 的 normal。

2. **查文档**（第一次做某种材质时）`list_texture_docs` → `read_texture_doc`
   至少读 `prompting` 和 `pbr_channels`。这不是可选步骤：通道色彩空间搞错，后面全白做。

3. **出候选**
   - 生图路线：`generate_texture`，一次出 2–4 张（`n`）。材质生成有随机性，选图比调 prompt 高效。
   - **矢量路线**（没配 API，或结构必须精确，如砖缝 10px、条纹间距）：`draw_texture`，AI 直接写 SVG。
     `tile_safe=true` 时用 3×3 拼贴裁中心，跨边界图形自动接上，平铺无缝是构造性的。
   - 矢量图天生"太干净"，接着用 `detail_texture` 叠颗粒/划痕/软斑补可信度。

4. **验收** `inspect_texture`
   看分辨率、通道数、平均色、接缝梯度差。**先量再选**，别靠肉眼看缩略图。

5. **迭代** `refine_texture`
   以上一步最好的候选为源，小步推进：`strength` 0.3–0.5 保留结构、改质感；0.6–0.8 换风格但可能丢细节。每轮固定一个变量（seed / prompt 的一个词 / strength），否则不知道是什么起的作用。

6. **补材质**（可选，本地算子）
   `matte_extract` 抠出污渍/贴花 → `place_overlays` 叠加 → `fabric_weave` 加织纹；
   每一步都产出新候选，可随时回退。细节与参数见 `compositing`。
   定稿前后还可以细修：`sample_texture` 量 → `adjust_regions` 局部调 → `brush_paint` 补笔 → `tune_response` 统一光感（见 `fine_edit`）。

7. **定稿** `accept_candidate`
   选定的候选升为主资产，进入 `active/`。之后所有派生都从它出发。

8. **修缝** `repair_texture_seam`
   在派生**之前**修。先修再派生，缝会被通道放大；派生后修，normal 会被抹平。

9. **派生通道** `derive_texture_maps`
   按需选通道，`pack` 用目标引擎的约定（见 `engine_packing`）。normal 的 `y_flip` 按引擎定：Blender/glTF/Unity 不翻，UE 翻。

10. **导出** `export_texture_set`
   输出二进制交付：Blender 用 EXR/TGA（EXR 保 16/32 bit 浮点，高度图必选），引擎用 DDS（BC7 颜色 / BC5 法线）或 KTX2。

## 每步都要回读的状态

`material_ball` 在定稿前后都能调：把候选打到球上看高光与起伏，比平面缩略图准。

`project_status` 返回当前项目有什么候选、主资产是谁、派生到哪一步、下一步该做什么。**长任务中途断了，先查状态再继续**，不要假设上一步成功。

## 常见流程错误

| 错误 | 后果 |
| --- | --- |
| 先生成派生再修缝 | 缝在 normal 里变成一条硬棱，无法修 |
| 只出一张就定稿 | 命中率低，反复重生成更费时 |
| 派生时换分辨率 | 通道之间像素不对齐，引擎里错位 |
| 用 JPG 存 normal | 块状压缩伪影，凹凸变成方格 |
| 忘记 y_flip | 凹变凸，光照全反 |
