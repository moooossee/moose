use crate::{core::new_id, i18n::gettext_noop};

use super::{Component, EditMode, Model, ModelFile, Options, Sampling, SigmaSchedule};

pub(crate) struct ModelGroup {
    pub title: &'static str,
    pub recipes: &'static [Recipe],
}

pub(crate) struct Recipe {
    pub name: &'static str,
    pub description: &'static str,
    pub model_card: Option<&'static str>,
    pub edit: EditMode,
    profiles: ProfileSet,
    pub sampling: Option<Sampling>,
    pub(super) files: &'static [Weights],
}

#[derive(Clone)]
pub(crate) struct ImageProfile {
    pub name: &'static str,
    pub options: Options,
}

impl ImageProfile {
    pub(crate) fn matches(&self, options: &Options) -> bool {
        let preset = &self.options;
        preset.width == options.width
            && preset.height == options.height
            && preset.steps == options.steps
            && preset.guidance == options.guidance
    }
}

#[derive(Clone, Copy)]
struct ProfileSet {
    size: u32,
    steps: u32,
    guidance: f32,
    preview: (u32, u32),
    detail: Option<(u32, u32)>,
    landscape: Option<(u32, u32)>,
}

impl ProfileSet {
    const fn new(
        size: u32,
        steps: u32,
        guidance: f32,
        preview: (u32, u32),
        detail: Option<(u32, u32)>,
    ) -> Self {
        Self {
            size,
            steps,
            guidance,
            preview,
            detail,
            landscape: Some(match size {
                512 => (576, 448),
                768 => (896, 640),
                _ => (1216, 832),
            }),
        }
    }

    const fn square_only(size: u32, steps: u32, guidance: f32) -> Self {
        Self {
            landscape: None,
            ..Self::new(size, steps, guidance, (size, steps), None)
        }
    }

    fn profile(&self, name: &'static str, width: u32, height: u32, steps: u32) -> ImageProfile {
        ImageProfile {
            name,
            options: Options {
                width,
                height,
                steps: Some(steps),
                guidance: Some(self.guidance),
                ..Options::default()
            },
        }
    }

    fn choices(&self) -> Vec<ImageProfile> {
        let mut profiles = vec![self.profile(
            gettext_noop("Recommended"),
            self.size,
            self.size,
            self.steps,
        )];
        let (size, steps) = self.preview;
        if self.preview != (self.size, self.steps) {
            profiles.push(self.profile(gettext_noop("Fast Preview"), size, size, steps));
        }
        if let Some((size, steps)) = self.detail {
            profiles.push(self.profile(gettext_noop("More Detail"), size, size, steps));
        }
        if let Some((width, height)) = self.landscape {
            profiles.push(self.profile(gettext_noop("Portrait"), height, width, self.steps));
            profiles.push(self.profile(gettext_noop("Landscape"), width, height, self.steps));
        }
        profiles
    }
}

const SD15_PROFILES: ProfileSet = ProfileSet::new(512, 28, 7.5, (512, 16), Some((512, 40)));
const SD1_PROFILES: ProfileSet = ProfileSet::new(512, 20, 7.5, (512, 14), Some((512, 32)));
const SD2_512_PROFILES: ProfileSet = ProfileSet::new(512, 25, 7.0, (512, 16), Some((512, 36)));
const SD2_768_PROFILES: ProfileSet = ProfileSet::new(768, 25, 7.0, (640, 16), Some((768, 36)));
const VEGA_PROFILES: ProfileSet = ProfileSet::new(1024, 30, 9.0, (768, 20), Some((1024, 40)));
const SDXL_PROFILES: ProfileSet = ProfileSet::new(1024, 30, 5.0, (768, 20), Some((1024, 45)));
const ANIMAGINE_PROFILES: ProfileSet = ProfileSet::new(1024, 28, 5.0, (1024, 28), None);
const SD3_PROFILES: ProfileSet = ProfileSet::new(1024, 28, 7.0, (768, 20), Some((1024, 40)));
const SD35_MEDIUM_PROFILES: ProfileSet =
    ProfileSet::new(1024, 40, 4.5, (768, 24), Some((1152, 48)));
const SD35_LARGE_PROFILES: ProfileSet = ProfileSet::new(1024, 28, 4.5, (768, 18), Some((1024, 40)));
const SSD_PROFILES: ProfileSet = ProfileSet::new(1024, 25, 7.0, (768, 18), Some((1024, 36)));
const SD_TURBO_PROFILES: ProfileSet = ProfileSet::new(512, 1, 1.0, (512, 1), None);
const SDXL_TURBO_PROFILES: ProfileSet = ProfileSet::new(512, 4, 1.0, (512, 1), None);
const SD35_TURBO_PROFILES: ProfileSet = ProfileSet::new(1024, 4, 1.0, (768, 4), None);
const Z_IMAGE_PROFILES: ProfileSet = ProfileSet::new(1024, 8, 1.0, (768, 8), None);
const KLEIN_PROFILES: ProfileSet = ProfileSet::new(1024, 4, 1.0, (768, 4), None);
const SDXS_PROFILES: ProfileSet = ProfileSet::square_only(512, 1, 1.0);
const REALVIS_PROFILES: ProfileSet = ProfileSet::new(1024, 50, 5.0, (1024, 50), None);
const ERNIE_TURBO_PROFILES: ProfileSet = ProfileSet::new(1024, 8, 1.0, (512, 8), None);
const OVIS_PROFILES: ProfileSet = ProfileSet::new(1024, 50, 5.0, (512, 20), None);
const FLUX3_PROFILES: ProfileSet = ProfileSet::new(1024, 16, 1.0, (768, 16), None);
const ANIMA_TURBO_PROFILES: ProfileSet = ProfileSet::new(1024, 10, 1.0, (768, 8), Some((1024, 12)));
const ANIMA_Q4_PROFILES: ProfileSet = ProfileSet::new(1024, 35, 5.0, (768, 30), Some((1024, 45)));
const QWEN_TURBO_STEPS: u32 = 8;
const QWEN_TURBO_PROFILES: ProfileSet =
    ProfileSet::new(1024, QWEN_TURBO_STEPS, 1.0, (768, QWEN_TURBO_STEPS), None);

pub(super) struct Weights {
    component: Component,
    pub(super) url: &'static str,
    bytes: u64,
    pub(super) sha256: &'static str,
}

impl Weights {
    const fn checkpoint(url: &'static str, bytes: u64, sha256: &'static str) -> Self {
        Self {
            component: Component::Checkpoint,
            url,
            bytes,
            sha256,
        }
    }
}

pub(crate) const MODEL_GROUPS: &[ModelGroup] = &[
    ModelGroup {
        title: gettext_noop("Compact Models"),
        recipes: COMPACT,
    },
    ModelGroup {
        title: gettext_noop("General-Purpose Models"),
        recipes: GENERAL,
    },
    ModelGroup {
        title: gettext_noop("Illustration"),
        recipes: ILLUSTRATION,
    },
    ModelGroup {
        title: gettext_noop("Photography and Design"),
        recipes: PHOTOGRAPHY_AND_DESIGN,
    },
    ModelGroup {
        title: gettext_noop("Editing with Instructions"),
        recipes: REFERENCE_EDITING,
    },
];

const SD35_CLIP_L: Weights = Weights {
    component: Component::ClipL,
    url: "https://huggingface.co/Comfy-Org/stable-diffusion-3.5/resolve/934251d1e6168bcb45a069abc5bd5cdd5f8fea00/text_encoders/clip_l.safetensors",
    bytes: 246_144_152,
    sha256: "660c6f5b1abae9dc498ac2d21e1347d2abdb0cf6c0c0c8576cd796491d9a6cdd",
};

const SD35_CLIP_G: Weights = Weights {
    component: Component::ClipG,
    url: "https://huggingface.co/Comfy-Org/stable-diffusion-3.5/resolve/934251d1e6168bcb45a069abc5bd5cdd5f8fea00/text_encoders/clip_g.safetensors",
    bytes: 1_389_382_176,
    sha256: "ec310df2af79c318e24d20511b601a591ca8cd4f1fce1d8dff822a356bcdb1f4",
};

const SD35_T5: Weights = Weights {
    component: Component::T5,
    url: "https://huggingface.co/second-state/stable-diffusion-3.5-medium-GGUF/resolve/58b78c305a43ddfcffe1ab54d7022995f61667ac/t5xxl-Q4_0.gguf",
    bytes: 2_752_841_312,
    sha256: "987ba47c158b890c274f78fd35324419f50941e846a49789f0977e9fe9d97ab7",
};

const FLUX2_VAE: Weights = Weights {
    component: Component::Vae,
    url: "https://huggingface.co/Comfy-Org/Flux-2-Klein-4B/resolve/5b3abca5c0dc1ecd4eaf3340868d09063fc1c965/split_files/vae/flux2-vae.safetensors",
    bytes: 336_211_292,
    sha256: "868fe7b343cc8f3a19dbcfcafbc3d5f888802be3f89bd81b65b3621a066ce8f3",
};

const ANIMA_CARD: &str = "https://huggingface.co/circlestone-labs/Anima";

const ANIMA_VAE: Weights = Weights {
    component: Component::Vae,
    url: "https://huggingface.co/circlestone-labs/Anima/resolve/6e0b2da2112573380abfb6a1435a60a994b254f2/split_files/vae/qwen_image_vae.safetensors",
    bytes: 253_806_246,
    sha256: "a70580f0213e67967ee9c95f05bb400e8fb08307e017a924bf3441223e023d1f",
};

const COMPACT: &[Recipe] = &[
    Recipe {
        name: "SDXS 512 DreamShaper",
        model_card: Some("https://huggingface.co/IDKiro/sdxs-512-dreamshaper"),
        description: gettext_noop("Quick square drafts in one step at 512 px"),
        edit: EditMode::None,
        profiles: SDXS_PROFILES,
        sampling: None,
        files: &[Weights::checkpoint(
            "https://huggingface.co/akleine/sdxs-512/resolve/17ef024d73ebee1db9b0643f9c90454dae6c5772/sdxs.safetensors",
            882_587_118,
            "6cca5bfd11b588cdfb4602018c7e623d24c95fdfdc5ab2d4b9e6978b3186980f",
        )],
    },
    Recipe {
        name: "Stable Diffusion 1.5 Q8",
        model_card: Some("https://huggingface.co/stable-diffusion-v1-5/stable-diffusion-v1-5"),
        description: gettext_noop("Everyday images and variations at 512 px with a small download"),
        edit: EditMode::ImageToImage,
        profiles: SD15_PROFILES,
        sampling: None,
        files: &[Weights::checkpoint(
            "https://huggingface.co/second-state/stable-diffusion-v1-5-GGUF/resolve/031b5f5df991f511b3f5fa8fed6d99048ababb69/stable-diffusion-v1-5-pruned-emaonly-Q8_0.gguf",
            1_763_578_176,
            "d0555243938c62faeefb4ac93f6c7a053ad373a4290c5256bce229aeb193bf94",
        )],
    },
    Recipe {
        name: "Segmind Vega",
        model_card: Some("https://huggingface.co/segmind/Segmind-Vega"),
        description: gettext_noop(
            "Everyday images and variations at 1024 px with a compact SDXL model",
        ),
        edit: EditMode::ImageToImage,
        profiles: VEGA_PROFILES,
        sampling: None,
        files: &[Weights::checkpoint(
            "https://huggingface.co/segmind/Segmind-Vega/resolve/7714c4363e5856ff974a4f4b068e8691f26d0b40/segmind-vega.safetensors",
            3_293_395_670,
            "94762e983e5942056be73c5c1d4464b8ffa1ada500b4fef1267550e2447953ce",
        )],
    },
];

const GENERAL: &[Recipe] = &[
    Recipe {
        name: "Z-Image Turbo Q4",
        model_card: Some("https://huggingface.co/Tongyi-MAI/Z-Image-Turbo"),
        description: gettext_noop("Quick full-size images and realistic scenes in eight steps"),
        edit: EditMode::None,
        profiles: Z_IMAGE_PROFILES,
        sampling: None,
        files: &[
            Weights {
                component: Component::Diffusion,
                url: "https://huggingface.co/leejet/Z-Image-Turbo-GGUF/resolve/c61c0e422dc8b541b7548cf33a4ef8302b0f8085/z_image_turbo-Q4_0.gguf",
                bytes: 3_683_370_944,
                sha256: "2bc57986874c84f7ec6d02d9d7070a53b0029954a0e38a6e1342eb91095572f5",
            },
            Weights {
                component: Component::Encoder,
                url: "https://huggingface.co/unsloth/Qwen3-4B-Instruct-2507-GGUF/resolve/a06e946bb6b655725eafa393f4a9745d460374c9/Qwen3-4B-Instruct-2507-Q4_K_M.gguf",
                bytes: 2_497_281_120,
                sha256: "3605803b982cb64aead44f6c1b2ae36e3acdb41d8e46c8a94c6533bc4c67e597",
            },
            Weights {
                component: Component::Vae,
                url: "https://huggingface.co/Comfy-Org/z_image_turbo/resolve/6fc90a3b1b653e935a0d175e260736de25b84df5/split_files/vae/ae.safetensors",
                bytes: 335_304_388,
                sha256: "afc8e28272cd15db3919bacdb6918ce9c1ed22e96cb12c4d5ed0fba823529e38",
            },
        ],
    },
    Recipe {
        name: "Stable Diffusion XL 1.0",
        model_card: Some("https://huggingface.co/stabilityai/stable-diffusion-xl-base-1.0"),
        description: gettext_noop("General-purpose artwork and image variations at 1024 px"),
        edit: EditMode::ImageToImage,
        profiles: SDXL_PROFILES,
        sampling: None,
        files: &[Weights {
            component: Component::Checkpoint,
            url: "https://huggingface.co/stabilityai/stable-diffusion-xl-base-1.0/resolve/462165984030d82259a11f4367a4eed129e94a7b/sd_xl_base_1.0.safetensors",
            bytes: 6_938_078_334,
            sha256: "31e35c80fc4829d14f90153f4c74cd59c90b779f6afe05a74cd6120b893f7e5b",
        }],
    },
    Recipe {
        name: "Stable Diffusion 3.5 Medium Q4",
        model_card: Some("https://huggingface.co/stabilityai/stable-diffusion-3.5-medium"),
        description: gettext_noop(
            "Detailed prompts with several subjects or specific compositions",
        ),
        edit: EditMode::None,
        profiles: SD35_MEDIUM_PROFILES,
        sampling: Some(Sampling::new("euler")),
        files: &[
            Weights::checkpoint(
                "https://huggingface.co/second-state/stable-diffusion-3.5-medium-GGUF/resolve/58b78c305a43ddfcffe1ab54d7022995f61667ac/sd3.5_medium-Q4_0.gguf",
                2_079_836_768,
                "3bb8c5e9ab0a841117089ed4ed81d885bb85161df2a766b812f829bc55b31adf",
            ),
            SD35_CLIP_L,
            SD35_CLIP_G,
            SD35_T5,
        ],
    },
];

const ILLUSTRATION: &[Recipe] = &[
    Recipe {
        name: "Animagine XL 4.0 Opt",
        model_card: Some("https://huggingface.co/cagliostrolab/animagine-xl-4.0"),
        description: gettext_noop("Anime-style illustrations and character art"),
        edit: EditMode::ImageToImage,
        profiles: ANIMAGINE_PROFILES,
        sampling: Some(Sampling::new("euler_a")),
        files: &[Weights::checkpoint(
            "https://huggingface.co/cagliostrolab/animagine-xl-4.0/resolve/4688bebb86806957f6f83c39f2573161630e22db/animagine-xl-4.0-opt.safetensors",
            6_938_350_040,
            "6327eca98bfb6538dd7a4edce22484a1bbc57a8cff6b11d075d40da1afb847ac",
        )],
    },
    Recipe {
        name: "Anima Turbo 1.1",
        model_card: Some(ANIMA_CARD),
        description: gettext_noop("Quick anime illustrations with a consistent default style"),
        edit: EditMode::None,
        profiles: ANIMA_TURBO_PROFILES,
        sampling: Some(Sampling::new("euler")),
        files: &[
            Weights {
                component: Component::Diffusion,
                url: "https://huggingface.co/circlestone-labs/Anima/resolve/6e0b2da2112573380abfb6a1435a60a994b254f2/split_files/diffusion_models/anima-turbo-v1.1.safetensors",
                bytes: 4_182_230_656,
                sha256: "fba11953276b57edf59d1dc4f1857ac05aa079c56f982b4d7c20298d57d3f7eb",
            },
            Weights {
                component: Component::Encoder,
                url: "https://huggingface.co/circlestone-labs/Anima/resolve/6e0b2da2112573380abfb6a1435a60a994b254f2/split_files/text_encoders/qwen_3_06b_base.safetensors",
                bytes: 1_192_135_096,
                sha256: "cd2a512003e2f9f3cd3c32a9c3573f820bb28c940f73c57b1ddaa983d9223eba",
            },
            ANIMA_VAE,
        ],
    },
    Recipe {
        name: "Anima Preview 3 Base Q4",
        model_card: Some(ANIMA_CARD),
        description: gettext_noop("Anime and stylized art with a smaller download"),
        edit: EditMode::None,
        profiles: ANIMA_Q4_PROFILES,
        sampling: Some(Sampling::new("er_sde")),
        files: &[
            Weights {
                component: Component::Diffusion,
                url: "https://huggingface.co/Bedovyy/Anima-GGUF/resolve/51ddc6044dc6f2bd96979f00465284470ce5b6bc/anima-preview3-base-Q4_K_M.gguf",
                bytes: 1_421_648_000,
                sha256: "31866c1b89984cf5c001866661639212da9e0dc576eb3ee3f758984ccf2806dc",
            },
            Weights {
                component: Component::Encoder,
                url: "https://huggingface.co/mradermacher/Qwen3-0.6B-Base-GGUF/resolve/b8b11a6dbbb14c739e25018f3f77abac860c28f4/Qwen3-0.6B-Base.Q4_K_M.gguf",
                bytes: 396_704_960,
                sha256: "1c728e4fe4abb28cde33b59cd66396e62b2ef755f53db44cdb54e9655b863782",
            },
            ANIMA_VAE,
        ],
    },
];

const PHOTOGRAPHY_AND_DESIGN: &[Recipe] = &[
    Recipe {
        name: "RealVisXL 5.0",
        model_card: Some("https://huggingface.co/SG161222/RealVisXL_V5.0"),
        description: gettext_noop("Photorealistic portraits, product photos and natural lighting"),
        edit: EditMode::ImageToImage,
        profiles: REALVIS_PROFILES,
        sampling: Some(Sampling {
            method: "dpm++2m",
            scheduler: Some("karras"),
            sigmas: None,
        }),
        files: &[Weights::checkpoint(
            "https://huggingface.co/SG161222/RealVisXL_V5.0/resolve/ac93e0dda1f6d448cae19bbfab8c5e720a5e48bc/RealVisXL_V5.0_fp16.safetensors",
            6_938_065_488,
            "6a35a7855770ae9820a3c931d4964c3817b6d9e3c6f9c4dabb5b3a94e5643b80",
        )],
    },
    Recipe {
        name: "ERNIE-Image-Turbo Q4",
        model_card: Some("https://huggingface.co/baidu/ERNIE-Image-Turbo"),
        description: gettext_noop("Quick drafts for posters and infographics with text"),
        edit: EditMode::None,
        profiles: ERNIE_TURBO_PROFILES,
        sampling: Some(Sampling {
            method: "euler",
            scheduler: Some("discrete"),
            sigmas: None,
        }),
        files: &[
            Weights {
                component: Component::Diffusion,
                url: "https://huggingface.co/unsloth/ERNIE-Image-Turbo-GGUF/resolve/a38270280633a5d318a9f51c18ef95eefb07c423/ernie-image-turbo-Q4_K_M.gguf",
                bytes: 5_019_124_416,
                sha256: "ed3e035b631da47b0469b314dcce0afc3618fc9386f1af3d3e28710181e21d93",
            },
            Weights {
                component: Component::Encoder,
                url: "https://huggingface.co/unsloth/Ministral-3-3B-Instruct-2512-GGUF/resolve/7564922f37fa5bbb62b87f09a55c12f1f91d7a6a/Ministral-3-3B-Instruct-2512-Q4_K_M.gguf",
                bytes: 2_146_497_824,
                sha256: "fd46fc371ff0509bfa8657ac956b7de8534d7d9baaa4947975c0648c3aa397f4",
            },
            Weights {
                component: Component::Vae,
                url: "https://huggingface.co/Comfy-Org/ERNIE-Image/resolve/50509a88bc4fb9e89583a98605f4c81dc221eb8c/vae/flux2-vae.safetensors",
                bytes: 336_213_556,
                sha256: "d64f3a68e1cc4f9f4e29b6e0da38a0204fe9a49f2d4053f0ec1fa1ca02f9c4b5",
            },
        ],
    },
    Recipe {
        name: "Ovis-Image 7B Q4",
        model_card: Some("https://huggingface.co/ATH-MaaS/Ovis-Image-7B"),
        description: gettext_noop("Posters, covers and layouts with text inside the image"),
        edit: EditMode::None,
        profiles: OVIS_PROFILES,
        sampling: Some(Sampling {
            method: "euler",
            scheduler: Some("flux"),
            sigmas: None,
        }),
        files: &[
            Weights {
                component: Component::Diffusion,
                url: "https://huggingface.co/leejet/Ovis-Image-7B-GGUF/resolve/0e0e56e1d63bf3c57282cf11846211e683f68871/ovis_image-Q4_0.gguf",
                bytes: 4_200_182_496,
                sha256: "59832ca60a34671579fdc95b48dd772c6014b793b497b4bdadf1f3017d1a0125",
            },
            Weights {
                component: Component::Encoder,
                url: "https://huggingface.co/Comfy-Org/Ovis-Image/resolve/b7d0cb855e82448c28936c9907a143bf319c80a0/split_files/text_encoders/ovis_2.5.safetensors",
                bytes: 5_140_950_080,
                sha256: "f453ee5e7a25cb23cf2adf7aae3e5b405f22097cb67f2cfcca029688cb3f740d",
            },
            Weights {
                component: Component::Vae,
                url: "https://huggingface.co/ATH-MaaS/Ovis-Image-7B/resolve/41be1c5821a92c970d63d7eb595a2fd3fe32b22e/ae.safetensors",
                bytes: 335_304_388,
                sha256: "afc8e28272cd15db3919bacdb6918ce9c1ed22e96cb12c4d5ed0fba823529e38",
            },
        ],
    },
];

const REFERENCE_EDITING: &[Recipe] = &[
    Recipe {
        name: "FLUX.2 Klein 4B Q4",
        model_card: Some("https://huggingface.co/black-forest-labs/FLUX.2-klein-4B"),
        description: gettext_noop(
            "Quick edits to colors, subjects and backgrounds in a reference image",
        ),
        edit: EditMode::Reference,
        profiles: KLEIN_PROFILES,
        sampling: Some(Sampling::new("euler")),
        files: &[
            Weights {
                component: Component::Diffusion,
                url: "https://huggingface.co/leejet/FLUX.2-klein-4B-GGUF/resolve/3b1f5a9dc3abb32238b053aeb3d823c30afdacbd/flux-2-klein-4b-Q4_0.gguf",
                bytes: 2_460_378_560,
                sha256: "d1023499ef3f2f82ff7c50e6778495195c1b6cc34835741778868428111f9ff4",
            },
            Weights {
                component: Component::Encoder,
                url: "https://huggingface.co/Qwen/Qwen3-4B-GGUF/resolve/bc640142c66e1fdd12af0bd68f40445458f3869b/Qwen3-4B-Q4_K_M.gguf",
                bytes: 2_497_280_256,
                sha256: "7485fe6f11af29433bc51cab58009521f205840f5b4ae3a32fa7f92e8534fdf5",
            },
            FLUX2_VAE,
        ],
    },
    Recipe {
        name: "FLUX.3 Image Klein Q4",
        model_card: Some("https://huggingface.co/black-forest-labs/flux-3-image-klein"),
        description: gettext_noop(
            "Detailed prompts for replacing objects or changing text in an image",
        ),
        edit: EditMode::Reference,
        profiles: FLUX3_PROFILES,
        sampling: Some(Sampling::new("euler")),
        files: &[
            Weights {
                component: Component::Diffusion,
                url: "https://huggingface.co/leejet/flux-3-image-klein-GGUF/resolve/57dfa91df2284f4985a4107c399d05d12e0f9b63/flux3-image-klein-Q4_0.gguf",
                bytes: 3_514_023_104,
                sha256: "22d0b1fa05f5ef63fa68eebe801a680e0456cb786af28be5952e10fb5c9004b2",
            },
            Weights {
                component: Component::Encoder,
                url: "https://huggingface.co/Qwen/Qwen3-VL-4B-Instruct-GGUF/resolve/1cd86afb9a95c410a6038ab3b40d8b578c892266/Qwen3VL-4B-Instruct-Q4_K_M.gguf",
                bytes: 2_497_281_664,
                sha256: "66358cb18bb6b3b1b6675aa412c7a88ef01d228f481184d13668e5201c730a0a",
            },
            FLUX2_VAE,
        ],
    },
];

const RETIRED: &[Recipe] = &[
    Recipe {
        name: "Qwen-Image 2.1 Turbo Q4",
        model_card: Some("https://huggingface.co/Qwen/Qwen-Image-2.1-Turbo"),
        description: gettext_noop(
            "Transparent backgrounds and reference-image edits for research or evaluation",
        ),
        edit: EditMode::Reference,
        profiles: QWEN_TURBO_PROFILES,
        sampling: Some(Sampling {
            sigmas: Some(SigmaSchedule {
                preset: "qwen-image-2.1-turbo",
                steps: QWEN_TURBO_STEPS,
            }),
            ..Sampling::new("euler")
        }),
        files: &[
            Weights {
                component: Component::Diffusion,
                url: "https://huggingface.co/unsloth/Qwen-Image-2.1-Turbo-GGUF/resolve/bd53e520a64472adaff780da0b2f2d7eb1605e30/qwen-image-2.1-turbo-Q4_K_M.gguf",
                bytes: 4_199_565_120,
                sha256: "8940e8b522af886e0c0f5afddf720e82dd223cb9a43580b5f61c4d740452ac20",
            },
            Weights {
                component: Component::Encoder,
                url: "https://huggingface.co/Qwen/Qwen3-VL-8B-Instruct-GGUF/resolve/f982a07559d4a2f6c8744d840bf6fccab30eea96/Qwen3VL-8B-Instruct-Q4_K_M.gguf",
                bytes: 5_027_784_800,
                sha256: "67d1659bfe71b89d50b45a4ad1a9e5b997e5bb16ce5da66a6a6167abd569e9e2",
            },
            Weights {
                component: Component::VisionEncoder,
                url: "https://huggingface.co/Qwen/Qwen3-VL-8B-Instruct-GGUF/resolve/f982a07559d4a2f6c8744d840bf6fccab30eea96/mmproj-Qwen3VL-8B-Instruct-F16.gguf",
                bytes: 1_159_029_824,
                sha256: "ca524100ebf825c9a870db1c580d03879e0da0ab2541697e2458e64891cf9d38",
            },
            Weights {
                component: Component::Vae,
                url: "https://huggingface.co/Comfy-Org/Qwen-Image-2.1/resolve/aacf31a6d48e707f352ecba714cee0680da3479b/vae/qwen_image_2.1_vae_bf16.safetensors",
                bytes: 675_509_688,
                sha256: "bb21f7473051e1ac368515dd3f2e15cd44d7a11748ee8823e1ddca3e4876b7c9",
            },
        ],
    },
    Recipe {
        name: "Stable Diffusion 1.5 FP16",
        model_card: None,
        description: gettext_noop("General-purpose model for a first test"),
        edit: EditMode::ImageToImage,
        profiles: SD15_PROFILES,
        sampling: None,
        files: &[Weights {
            component: Component::Checkpoint,
            url: "https://huggingface.co/Comfy-Org/stable-diffusion-1.5/resolve/9cfd069101959ca3828bf9c04a4419870832b74f/v1-5-pruned-emaonly-fp16.safetensors",
            bytes: 2_132_696_762,
            sha256: "e9476a13728cd75d8279f6ec8bad753a66a1957ca375a1464dc63b37db6e3916",
        }],
    },
    Recipe {
        name: "Stable Diffusion 1.4 Q4",
        model_card: None,
        description: gettext_noop("Compact 512 px model for generation and editing"),
        edit: EditMode::ImageToImage,
        profiles: SD1_PROFILES,
        sampling: None,
        files: &[Weights::checkpoint(
            "https://huggingface.co/second-state/stable-diffusion-v-1-4-GGUF/resolve/f6d6d9b5557059fa781631aab3504b0b9ba6a8a5/stable-diffusion-v1-4-Q4_0.gguf",
            1_566_768_416,
            "520134c0b0135ba806e9a7af241b4256294d3ec596dc07192c5168e1c0e35498",
        )],
    },
    Recipe {
        name: "Stable Diffusion 2.0 (512 px)",
        model_card: None,
        description: gettext_noop("Generation and editing at 512 px"),
        edit: EditMode::ImageToImage,
        profiles: SD2_512_PROFILES,
        sampling: None,
        files: &[Weights::checkpoint(
            "https://huggingface.co/sd2-community/stable-diffusion-2-base/resolve/f5bc1bd97485577aa0b946fa8a9004e2ec147402/512-base-ema.safetensors",
            5_214_604_494,
            "ab800444cdd1e6ade2236874dd28db9608d1d740aaf6087c7273884140612993",
        )],
    },
    Recipe {
        name: "Stable Diffusion 2.0 (768 px)",
        model_card: None,
        description: gettext_noop("Generation and editing at 768 px"),
        edit: EditMode::ImageToImage,
        profiles: SD2_768_PROFILES,
        sampling: None,
        files: &[Weights::checkpoint(
            "https://huggingface.co/sd2-community/stable-diffusion-2/resolve/2511124fabf8bf30c0ca9dccd9729e7f0f2fa669/768-v-ema.safetensors",
            5_214_604_494,
            "703d49a1d847b218c5c230fce80ba1f73f848bc3afc06e48e727ee47fdf06b1f",
        )],
    },
    Recipe {
        name: "Stable Diffusion 2.1 (512 px)",
        model_card: None,
        description: gettext_noop("Updated 512 px model for generation and editing"),
        edit: EditMode::ImageToImage,
        profiles: SD2_512_PROFILES,
        sampling: None,
        files: &[Weights::checkpoint(
            "https://huggingface.co/Manojb/stable-diffusion-2-1-base/resolve/0094d483a120f3f33dafbd187ea4aa60d10de75c/v2-1_512-ema-pruned.safetensors",
            5_214_604_494,
            "df955bdf6b682338ea9b55dfc0d8f3475aadf4836e204893d28b82355e0956d2",
        )],
    },
    Recipe {
        name: "Stable Diffusion 2.1 (768 px)",
        model_card: None,
        description: gettext_noop("Updated 768 px model for generation and editing"),
        edit: EditMode::ImageToImage,
        profiles: SD2_768_PROFILES,
        sampling: None,
        files: &[Weights::checkpoint(
            "https://huggingface.co/webui/stable-diffusion-2-1/resolve/a2b4ff9012740040ccae8c31d322325188bf5f7a/v2-1_768-ema-pruned-fp16.safetensors",
            2_607_385_193,
            "370234eabba70b10654f6d2508cf28f946de41c43e30ed3eb44ce5850e9c847b",
        )],
    },
    Recipe {
        name: "Stable Diffusion Turbo",
        model_card: None,
        description: gettext_noop("Single-step generation at 512 px"),
        edit: EditMode::None,
        profiles: SD_TURBO_PROFILES,
        sampling: Some(Sampling::new("euler")),
        files: &[Weights::checkpoint(
            "https://huggingface.co/stabilityai/sd-turbo/resolve/b261bac6fd2cf515557d5d0707481eafa0485ec2/sd_turbo.safetensors",
            5_214_561_328,
            "3f067a1b943cf162f2b8f8588f6cf5824bd5b4c7d1d88d87164b9ca123616549",
        )],
    },
    Recipe {
        name: "Stable Diffusion 1.1",
        model_card: None,
        description: gettext_noop("Original CompVis checkpoint for generation and editing"),
        edit: EditMode::ImageToImage,
        profiles: SD1_PROFILES,
        sampling: None,
        files: &[Weights::checkpoint(
            "https://huggingface.co/CompVis/stable-diffusion-v-1-1-original/resolve/4af21d8d72447c27b5ba6fa1c86b6df07da3c4e6/sd-v1-1.ckpt",
            4_265_380_512,
            "86cd1d3ccb044d7ba8db743d717c9bac603c4043508ad2571383f954390f3cea",
        )],
    },
    Recipe {
        name: "Stable Diffusion 1.2",
        model_card: None,
        description: gettext_noop("Original CompVis checkpoint for generation and editing"),
        edit: EditMode::ImageToImage,
        profiles: SD1_PROFILES,
        sampling: None,
        files: &[Weights::checkpoint(
            "https://huggingface.co/CompVis/stable-diffusion-v-1-2-original/resolve/affd5d8c5fda56a6c7cdc10aa18f1e37329ebd96/sd-v1-2.ckpt",
            4_265_380_512,
            "3b87d30facd5bafca1cbed71cfb86648aad75d1c264663c0cc78c7aea8daec0d",
        )],
    },
    Recipe {
        name: "Stable Diffusion 1.3",
        model_card: None,
        description: gettext_noop("Original CompVis checkpoint for generation and editing"),
        edit: EditMode::ImageToImage,
        profiles: SD1_PROFILES,
        sampling: None,
        files: &[Weights::checkpoint(
            "https://huggingface.co/CompVis/stable-diffusion-v-1-3-original/resolve/3d1f90b6a4affd6565e502f3b40525cd2ab29ae0/sd-v1-3.ckpt",
            4_265_380_512,
            "2cff93af4dcc07c3e03110205988ff98481e86539c51a8098d4f2236e41f7f2f",
        )],
    },
    Recipe {
        name: "SDXL Turbo FP16",
        model_card: None,
        description: gettext_noop("Fast generation in a few steps"),
        edit: EditMode::None,
        profiles: SDXL_TURBO_PROFILES,
        sampling: None,
        files: &[Weights {
            component: Component::Checkpoint,
            url: "https://huggingface.co/stabilityai/sdxl-turbo/resolve/71153311d3dbb46851df1931d3ca6e939de83304/sd_xl_turbo_1.0_fp16.safetensors",
            bytes: 6_938_081_905,
            sha256: "e869ac7d6942cb327d68d5ed83a40447aadf20e0c3358d98b2cc9e270db0da26",
        }],
    },
    Recipe {
        name: "Segmind SSD-1B",
        model_card: None,
        description: gettext_noop("Smaller SDXL model for generation and editing"),
        edit: EditMode::ImageToImage,
        profiles: SSD_PROFILES,
        sampling: None,
        files: &[Weights::checkpoint(
            "https://huggingface.co/segmind/SSD-1B/resolve/60987f37e94cd59c36b1cba832b9f97b57395a10/SSD-1B-A1111.safetensors",
            4_465_671_322,
            "1895a00bfc769a00b0c0c43a95e433e79e9db8a85402b45a33e8448785bde94d",
        )],
    },
    Recipe {
        name: "Stable Diffusion 3 Medium Q4",
        model_card: None,
        description: gettext_noop("Compact model for generation at 1024 px"),
        edit: EditMode::None,
        profiles: SD3_PROFILES,
        sampling: Some(Sampling::new("euler")),
        files: &[Weights::checkpoint(
            "https://huggingface.co/second-state/stable-diffusion-3-medium-GGUF/resolve/d256fb23cb584e962b2c3407034986b1be8cbb9e/sd3-medium-Q4_0.gguf",
            4_553_447_552,
            "16beee71bcc1f0e9e70a4846116534a643eed5e6a7d4a03b7568b758a14049ab",
        )],
    },
    Recipe {
        name: "Stable Diffusion 3.5 Large Q4",
        model_card: None,
        description: gettext_noop("Detailed generation at 1024 px"),
        edit: EditMode::None,
        profiles: SD35_LARGE_PROFILES,
        sampling: Some(Sampling::new("euler")),
        files: &[
            Weights::checkpoint(
                "https://huggingface.co/stduhpf/SD3.5-Large-GGUF-mixed-sdcpp/resolve/d8bd6601dbcaae9597ae9c97be00c3582d48817b/legacy/sd3.5_large-iq4_nl.gguf",
                5_107_297_824,
                "1aaa6d6f14a60d84ff6763bb33a94fd989efc22c5bd9a69913f03e9cd6f7c81b",
            ),
            SD35_CLIP_L,
            SD35_CLIP_G,
            SD35_T5,
        ],
    },
    Recipe {
        name: "Stable Diffusion 3.5 Large Turbo Q4",
        model_card: None,
        description: gettext_noop("Fast generation at 1024 px"),
        edit: EditMode::None,
        profiles: SD35_TURBO_PROFILES,
        sampling: Some(Sampling::new("euler")),
        files: &[
            Weights::checkpoint(
                "https://huggingface.co/stduhpf/SD3.5-Large-Turbo-GGUF-mixed-sdcpp/resolve/d86a4ff5ea739541f970e6d551e617a41028ca98/legacy/sd3.5_large_turbo-iq4_nl.gguf",
                5_107_297_824,
                "1bd6f9409e1f6f6e5dc6b4010635b3317db4e8fe8ee0f25519f058996da9d422",
            ),
            SD35_CLIP_L,
            SD35_CLIP_G,
            SD35_T5,
        ],
    },
];

impl Recipe {
    pub(crate) fn size(&self) -> u64 {
        self.files.iter().map(|file| file.bytes).sum()
    }

    pub(crate) fn matches(&self, model: &Model) -> bool {
        self.files.len() == model.files.len()
            && self.files.iter().all(|expected| {
                model.files.iter().any(|stored| {
                    stored.component == expected.component
                        && stored.bytes == expected.bytes
                        && filename(&stored.name) == filename(expected.url)
                })
            })
    }

    pub(super) fn model(&self) -> Model {
        Model {
            id: new_id(),
            name: self.name.to_owned(),
            can_generate: true,
            edit: self.edit,
            files: self
                .files
                .iter()
                .map(|file| ModelFile {
                    component: file.component,
                    name: filename(file.url).to_owned(),
                    bytes: file.bytes,
                })
                .collect(),
        }
    }

    pub(crate) fn profiles(&self) -> Vec<ImageProfile> {
        self.profiles.choices()
    }
}

pub(crate) fn recipe_for(model: &Model) -> Option<&'static Recipe> {
    MODEL_GROUPS
        .iter()
        .flat_map(|group| group.recipes)
        .chain(RETIRED)
        .find(|recipe| recipe.matches(model))
}

fn filename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}
