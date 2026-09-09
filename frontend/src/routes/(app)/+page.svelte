<script lang="ts">
	import * as Card from '$lib/components/ui/card/index.js';

	let { data } = $props();
</script>

<h1 class="mb-6 text-2xl font-semibold tracking-tight">Hi, {data.user.display_name}</h1>

<Card.Root>
	<Card.Header>
		<Card.Title>Your groups</Card.Title>
		<Card.Description>Groups you share expenses in will show up here.</Card.Description>
	</Card.Header>
	<Card.Content>
		<p class="text-sm text-muted-foreground">No groups yet.</p>
	</Card.Content>
</Card.Root>
