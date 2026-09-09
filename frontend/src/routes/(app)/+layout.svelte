<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Button } from '$lib/components/ui/button/index.js';
	import ModeToggle from '$lib/components/ModeToggle.svelte';

	let { data, children } = $props();
</script>

<header class="border-b">
	<div class="mx-auto flex h-14 max-w-5xl items-center justify-between px-4">
		<a href={resolve('/')} class="flex flex-row gap-2 font-semibold tracking-tight">
			<img src="/ourtab.svg" alt="ourtab" class="h-6 w-6 dark:invert-100" />
			<div class="text-xl font-semibold">ourtab</div>
		</a>
		<div class="flex items-center gap-4">
			<span class="text-sm text-muted-foreground">{data.user.display_name}</span>
			<ModeToggle />
			<form method="POST" action="/logout" use:enhance>
				<Button type="submit" variant="outline" size="sm">Log out</Button>
			</form>
		</div>
	</div>
</header>

<main class="mx-auto max-w-5xl px-4 py-8">
	{@render children()}
</main>
